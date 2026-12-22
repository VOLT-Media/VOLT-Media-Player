use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;

struct SeededMovie {
    library_id: String,
    movie_id: String,
}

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

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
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

fn store_library_repository(app: &Arc<App>) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    Err(anyhow::anyhow!("app datastore is not configured"))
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

fn seed_movie(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<SeededMovie> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(library.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;

    let movie = repository
        .list_movies(&[library.id])?
        .into_iter()
        .next()
        .context("resolved movie")?;

    Ok(SeededMovie {
        library_id: jellyfin_guid_string(library.id),
        movie_id: jellyfin_guid_string(movie.id),
    })
}

fn seed_series(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("tv");
    create_media_file(
        &library_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode video bytes",
    )?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Shows".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(library.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;

    Ok(jellyfin_guid_string(library.id))
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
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
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn item_ancestors_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_ancestors_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn item_ancestors_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = get_json(
        router,
        &format!("/Items/{}/Ancestors", uuid::Uuid::now_v7()),
        None,
    )
    .await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn item_ancestors_should_return_library_and_root_for_movie() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        movie_ancestors_case(config, &root, "item-ancestors-owner", expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn item_ancestors_should_return_root_for_library_folder() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        item_ancestors_should_return_root_for_library_folder_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn item_ancestors_should_return_root_for_library_folder_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-ancestors-library-owner")?;
    let seeded = seed_movie(&app, &token, root)?;
    let router = router(app);

    let (status, body) = get_json(
        router,
        &format!("/Items/{}/Ancestors", seeded.library_id),
        Some(&token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().map(Vec::len), Some(1));
    assert_eq!(body[0]["Name"], "Root");
    assert_eq!(body[0]["Type"], "Folder");

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn item_ancestors_should_return_series_season_and_episode_hierarchy() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        item_ancestors_should_return_series_season_and_episode_hierarchy_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

async fn item_ancestors_should_return_series_season_and_episode_hierarchy_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-ancestors-series-owner")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let user_id = actor.user_id().context("authenticated owner user id")?;
    let library_id = seed_series(&app, &token, root)?;
    let router = router(app);

    assert_series_ancestors(router, &token, &user_id.to_string(), &library_id).await
}

#[tokio::test(flavor = "multi_thread")]
async fn item_ancestors_should_validate_item_ids() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_ancestors_should_validate_item_ids_case(config, expected_engine).await
    })
    .await
}

async fn item_ancestors_should_validate_item_ids_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-ancestors-validation-owner")?;
    let router = router(app);

    let (bad_status, _body) =
        get_json(router.clone(), "/Items/not-a-uuid/Ancestors", Some(&token)).await?;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    let (missing_status, _body) = get_json(
        router,
        &format!("/Items/{}/Ancestors", uuid::Uuid::now_v7()),
        Some(&token),
    )
    .await?;
    assert_eq!(missing_status, StatusCode::NOT_FOUND);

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
        eprintln!("skipping PostgreSQL item ancestors smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_item_ancestors_{}", uuid::Uuid::now_v7().simple());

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

async fn movie_ancestors_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let seeded = seed_movie(&app, &token, root)?;
    let router = router(app);

    assert_movie_ancestors(router, &token, &seeded).await
}

async fn assert_movie_ancestors(
    router: axum::Router,
    token: &str,
    seeded: &SeededMovie,
) -> Result<()> {
    let (status, body) = get_json(
        router,
        &format!("/Items/{}/Ancestors", seeded.movie_id),
        Some(token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().map(Vec::len), Some(2));
    assert_eq!(body[0]["Id"], seeded.library_id);
    assert_eq!(body[0]["Name"], "Films");
    assert_eq!(body[0]["Type"], "CollectionFolder");
    assert_eq!(body[1]["Name"], "Root");
    assert_eq!(body[1]["Type"], "Folder");

    Ok(())
}

async fn assert_series_ancestors(
    router: axum::Router,
    token: &str,
    user_id: &str,
    library_id: &str,
) -> Result<()> {
    let (series_status, series_body) = get_json(
        router.clone(),
        &format!("/Items?UserId={user_id}&ParentId={library_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(series_status, StatusCode::OK);
    let series_id = series_body["Items"][0]["Id"]
        .as_str()
        .context("series id")?
        .to_string();

    let (season_status, season_body) = get_json(
        router.clone(),
        &format!("/Shows/{series_id}/Seasons?UserId={user_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(season_status, StatusCode::OK);
    let season_id = season_body["Items"][0]["Id"]
        .as_str()
        .context("season id")?
        .to_string();

    let (episode_status, episode_body) = get_json(
        router.clone(),
        &format!("/Shows/{series_id}/Episodes?UserId={user_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(episode_status, StatusCode::OK);
    let episode_id = episode_body["Items"][0]["Id"]
        .as_str()
        .context("episode id")?
        .to_string();

    let (season_ancestor_status, season_ancestors) = get_json(
        router.clone(),
        &format!("/Items/{season_id}/Ancestors"),
        Some(token),
    )
    .await?;
    assert_eq!(season_ancestor_status, StatusCode::OK);
    assert_eq!(season_ancestors.as_array().map(Vec::len), Some(3));
    assert_eq!(season_ancestors[0]["Id"], series_id);
    assert_eq!(season_ancestors[0]["Name"], "Station Eleven");
    assert_eq!(season_ancestors[0]["Type"], "Series");
    assert_eq!(season_ancestors[1]["Id"], library_id);
    assert_eq!(season_ancestors[1]["Name"], "Shows");
    assert_eq!(season_ancestors[1]["Type"], "CollectionFolder");
    assert_eq!(season_ancestors[2]["Name"], "Root");

    let (episode_ancestor_status, episode_ancestors) = get_json(
        router,
        &format!("/Items/{episode_id}/Ancestors"),
        Some(token),
    )
    .await?;
    assert_eq!(episode_ancestor_status, StatusCode::OK);
    assert_eq!(episode_ancestors.as_array().map(Vec::len), Some(4));
    assert_eq!(episode_ancestors[0]["Id"], season_id);
    assert_eq!(episode_ancestors[0]["Name"], "Season 1");
    assert_eq!(episode_ancestors[0]["Type"], "Season");
    assert_eq!(episode_ancestors[1]["Id"], series_id);
    assert_eq!(episode_ancestors[1]["Name"], "Station Eleven");
    assert_eq!(episode_ancestors[1]["Type"], "Series");
    assert_eq!(episode_ancestors[2]["Id"], library_id);
    assert_eq!(episode_ancestors[2]["Name"], "Shows");
    assert_eq!(episode_ancestors[2]["Type"], "CollectionFolder");
    assert_eq!(episode_ancestors[3]["Name"], "Root");

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
