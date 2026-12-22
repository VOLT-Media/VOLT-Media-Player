use std::{future::Future, sync::Arc};

use anyhow::{Context, Result, anyhow};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_model::player::PlayerTitleKind;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
}

fn access_token(app: &App, username: &str, client_device_id: &str) -> Result<String> {
    let auth = app.sign_in(SignInCommand {
        username: username.to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn owner_access(app: &App, device_id: &str) -> Result<(String, String)> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok((auth.access_token, auth.viewer.profile.id.to_string()))
}

fn viewer_access(app: &App, device_id: &str) -> Result<(String, String)> {
    let user = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let token = access_token(app, "viewer", device_id)?;
    Ok((token, user.id.to_string()))
}

fn store_library_repository(app: &Arc<App>) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    Err(anyhow!("app datastore is not configured"))
}

fn create_media_file(root: &std::path::Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn stub_technical_details() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
        duration_ms: Some(90_000),
        container: Some("mp4".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("High".to_string()),
        video_level: Some("4.1".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: Some("1:1".to_string()),
        video_display_aspect_ratio: Some("16:9".to_string()),
        video_is_anamorphic: Some(false),
        video_chroma_subsampling: Some("4:2:0".to_string()),
        video_color_range: None,
        video_color_range_type: None,
        video_color_space: None,
        video_color_transfer: None,
        video_color_primaries: None,
        video_dovi_profile: None,
        video_dovi_level: None,
        video_dovi_bl_signal_compatibility_id: None,
        width: Some(1920),
        height: Some(1080),
        frame_rate: Some(23.976),
        bitrate_bps: Some(2_500_000),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn seed_movie_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<()> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
    create_media_file(&library_path, "Dune (2021).mp4", b"dune video bytes")?;
    create_media_file(
        &library_path,
        "Interstellar (2014).mp4",
        b"interstellar video bytes",
    )?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    Ok(())
}

fn movie_title_ref(app: &App, token: &str, title: &str) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    for library in app.player_libraries(&actor)? {
        let page = LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, 0)?;
        let Some(page) = app.player_library(&actor, &library.slug, page)? else {
            continue;
        };
        if let Some(card) = page
            .items
            .into_iter()
            .find(|card| card.kind == PlayerTitleKind::Movie && card.title == title)
        {
            return Ok(card.title_ref);
        }
    }
    Err(anyhow!("movie title ref not found for {title}"))
}

async fn get_json(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn movie_recommendations_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        movie_recommendations_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn movie_recommendations_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = get_json(router, "/Movies/Recommendations", None).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn movie_recommendations_should_return_user_signal_categories() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        movie_recommendations_signal_categories_case(config, &root, expected_engine).await
    })
    .await
}

async fn movie_recommendations_signal_categories_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (token, _user_id) = owner_access(&app, "movies-recommendations-owner")?;
    seed_movie_catalog(&app, &token, root)?;
    let actor = app.authenticate_access_token(&token, false)?;
    let arrival_ref = movie_title_ref(&app, &token, "Arrival")?;
    let dune_ref = movie_title_ref(&app, &token, "Dune")?;
    app.set_user_item_played(&actor, &arrival_ref, true, Some(1_700_000_000_000))?;
    app.set_user_item_favorite(&actor, &dune_ref, true)?;
    let router = router(app);

    let (status, body) = get_json(
        router,
        "/Movies/Recommendations?CategoryLimit=2&ItemLimit=1",
        Some(&token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().map(Vec::len), Some(2));
    assert_eq!(body[0]["RecommendationType"], "SimilarToRecentlyPlayed");
    assert_eq!(body[0]["BaselineItemName"], "Arrival");
    assert_eq!(body[0]["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(body[0]["Items"][0]["Name"], "Dune");
    assert_eq!(body[0]["Items"][0]["Type"], "Movie");
    assert_eq!(body[0]["Items"][0]["MediaType"], "Video");
    let movie_item = body[0]["Items"][0]
        .as_object()
        .context("movie recommendation item should be an object")?;
    assert!(movie_item.contains_key("OriginalTitle"));
    assert!(movie_item["OriginalTitle"].is_null());
    assert_eq!(movie_item["ExternalUrls"].as_array().map(Vec::len), Some(0));
    assert!(
        movie_item["ImageBlurHashes"]
            .as_object()
            .is_some_and(|hashes| hashes.is_empty())
    );
    assert_eq!(body[1]["RecommendationType"], "SimilarToLikedItem");
    assert_eq!(body[1]["BaselineItemName"], "Dune");
    assert_eq!(body[1]["Items"][0]["Name"], "Interstellar");

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn movie_recommendations_should_validate_query_and_user_visibility() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        movie_recommendations_validate_query_and_user_visibility_case(config, expected_engine).await
    })
    .await
}

async fn movie_recommendations_validate_query_and_user_visibility_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (_owner_token, owner_id) = owner_access(&app, "movies-recommendations-owner-validation")?;
    let (viewer_token, _viewer_id) = viewer_access(&app, "movies-recommendations-viewer")?;
    let router = router(app);

    let (invalid_limit, _body) = get_json(
        router.clone(),
        "/Movies/Recommendations?CategoryLimit=-1",
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(invalid_limit, StatusCode::BAD_REQUEST);

    let (forbidden, _body) = get_json(
        router,
        &format!("/Movies/Recommendations?UserId={owner_id}"),
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(forbidden, StatusCode::FORBIDDEN);

    Ok(())
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(
        test_config(temp.path()),
        temp.path().to_path_buf(),
        DatastoreEngine::Sqlite,
    )
    .await?;

    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL movies compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_movies_compat_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path().to_path_buf(), DatastoreEngine::Postgres).await
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
