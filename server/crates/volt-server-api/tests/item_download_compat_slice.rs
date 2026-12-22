use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_RANGE, RANGE};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::{AssignableRole, LibraryAction, ScopedResourceKind};
use volt_model::identity::policy::UserPolicy;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{
    CreateUserCommand, DeviceRegistration, GrantScopedEntitlementCommand, ScopedEntitlement,
    SignInCommand,
};
use volt_server_core::library::commands::AddLibraryRoot;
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

fn seed_movie(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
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
    let movie = repository
        .list_movies(&[root.id])?
        .into_iter()
        .next()
        .context("resolved movie")?;
    Ok(movie.id.to_string())
}

async fn get(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
    range: Option<&str>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(range) = range {
        builder = builder.header(RANGE, range);
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
    Ok((status, headers, body))
}

#[tokio::test(flavor = "multi_thread")]
async fn item_download_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_download_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn item_download_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _headers, _body) = get(
        router,
        &format!("/Items/{}/Download", uuid::Uuid::now_v7()),
        None,
        None,
    )
    .await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn item_download_should_stream_original_file_and_ranges() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        item_download_case(config, &root, "item-download-owner", expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn item_download_should_return_not_found_for_unknown_item() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_download_should_return_not_found_for_unknown_item_case(config, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn item_file_should_require_play_when_download_is_disabled() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        item_file_should_require_play_when_download_is_disabled_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn item_download_should_return_not_found_for_unknown_item_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-download-missing-owner")?;
    let router = router(app);

    let (status, _headers, _body) = get(
        router,
        &format!("/Items/{}/Download", uuid::Uuid::now_v7()),
        Some(&token),
        None,
    )
    .await?;

    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

async fn item_file_should_require_play_when_download_is_disabled_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app, "item-file-browse-owner")?;
    let movie_id = seed_movie(&app, &owner_token, root)?;
    let owner_actor = app.authenticate_access_token(&owner_token, false)?;
    let root_id = app
        .library_roots(&owner_actor)?
        .into_iter()
        .next()
        .context("seeded library root")?
        .id;

    let viewer = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    app.set_user_policy(
        &app.system_actor(),
        viewer.id,
        UserPolicy {
            download_allowed: false,
            ..UserPolicy::default()
        },
    )?;
    app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
        user_id: viewer.id,
        resource_kind: ScopedResourceKind::Library,
        resource_id: root_id.to_string(),
        entitlement: ScopedEntitlement::Library(LibraryAction::Browse),
    })?;

    let viewer_auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "item-file-browse-viewer".to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let router = router(app.clone());

    // Browse alone lists the title but must not hand out the original file.
    let (browse_only_status, _headers, _body) = get(
        router.clone(),
        &format!("/Items/{movie_id}/File"),
        Some(&viewer_auth.access_token),
        None,
    )
    .await?;
    assert_eq!(browse_only_status, StatusCode::FORBIDDEN);

    app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
        user_id: viewer.id,
        resource_kind: ScopedResourceKind::Library,
        resource_id: root_id.to_string(),
        entitlement: ScopedEntitlement::Library(LibraryAction::Play),
    })?;
    let viewer_auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "item-file-play-viewer".to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;

    let (file_status, _file_headers, file_body) = get(
        router.clone(),
        &format!("/Items/{movie_id}/File"),
        Some(&viewer_auth.access_token),
        None,
    )
    .await?;
    assert_eq!(file_status, StatusCode::OK);
    assert_eq!(file_body, b"arrival video bytes");

    let (download_status, _download_headers, _download_body) = get(
        router,
        &format!("/Items/{movie_id}/Download"),
        Some(&viewer_auth.access_token),
        None,
    )
    .await?;
    assert_eq!(download_status, StatusCode::FORBIDDEN);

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
        eprintln!("skipping PostgreSQL item download smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_item_download_{}", uuid::Uuid::now_v7().simple());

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

async fn item_download_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let movie_id = seed_movie(&app, &token, root)?;
    let router = router(app);

    let (download_status, download_headers, download_body) = get(
        router.clone(),
        &format!("/Items/{movie_id}/Download"),
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(download_status, StatusCode::OK);
    assert_eq!(download_body, b"arrival video bytes");
    assert!(
        download_headers[CONTENT_DISPOSITION]
            .to_str()?
            .starts_with("attachment")
    );

    let (file_status, file_headers, file_body) = get(
        router.clone(),
        &format!("/Items/{movie_id}/File"),
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(file_status, StatusCode::OK);
    assert_eq!(file_body, b"arrival video bytes");
    assert!(
        file_headers[CONTENT_DISPOSITION]
            .to_str()?
            .starts_with("inline")
    );

    let (range_status, range_headers, range_body) = get(
        router,
        &format!("/Items/{movie_id}/Download"),
        Some(&token),
        Some("bytes=8-12"),
    )
    .await?;
    assert_eq!(range_status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(range_body, b"video");
    assert_eq!(range_headers[CONTENT_RANGE].to_str()?, "bytes 8-12/19");

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
