use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::{MediaAttachmentTrack, MediaSourceTechnicalDetails};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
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

fn technical_details_with_attachment() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
        duration_ms: Some(90_000),
        container: Some("mkv".to_string()),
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
        attachment_tracks: vec![MediaAttachmentTrack {
            stream_index: 3,
            codec: Some("ttf".to_string()),
            codec_tag: None,
            file_name: Some("NotoSans.ttf".to_string()),
            mime_type: Some("font/ttf".to_string()),
            comment: Some("subtitle font".to_string()),
            attached_picture: false,
        }],
        chapters: Vec::new(),
    }
}

fn seed_movie_with_attachment(
    app: &Arc<App>,
    token: &str,
    root: &std::path::Path,
) -> Result<(String, String)> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mkv", b"video bytes")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .context("candidate after scan")?;
    let media_source_id = candidate.media_source.id;
    let repository = store_library_repository(app)?;
    repository.apply_probe_success(media_source_id, &technical_details_with_attachment())?;
    app.resolve_pending_library_metadata(&actor, 10)?;

    let movie_id = repository
        .list_movies(&[root.id])?
        .into_iter()
        .next()
        .context("resolved movie")?
        .id
        .to_string();
    Ok((movie_id, media_source_id.to_string()))
}

async fn get_status(router: axum::Router, uri: &str, token: Option<&str>) -> Result<StatusCode> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    Ok(response.status())
}

#[tokio::test(flavor = "multi_thread")]
async fn video_attachments_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        video_attachments_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn video_attachments_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);
    let status = get_status(
        router,
        &format!(
            "/Videos/{}/{}/Attachments/3",
            uuid::Uuid::now_v7(),
            uuid::Uuid::now_v7()
        ),
        None,
    )
    .await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn video_attachments_should_validate_route_values() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        video_attachments_should_validate_route_values_case(config, expected_engine).await
    })
    .await
}

async fn video_attachments_should_validate_route_values_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "video-attachments-validation-owner")?;
    let router = router(app);
    let video_id = uuid::Uuid::now_v7();
    let media_source_id = uuid::Uuid::now_v7();

    assert_eq!(
        get_status(
            router.clone(),
            &format!("/Videos/not-a-uuid/{media_source_id}/Attachments/3"),
            Some(&token)
        )
        .await?,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get_status(
            router.clone(),
            &format!("/Videos/{video_id}/not-a-source/Attachments/3"),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(
            router.clone(),
            &format!("/Videos/{video_id}/{media_source_id}/Attachments/not-a-number"),
            Some(&token)
        )
        .await?,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get_status(
            router,
            &format!("/Videos/{video_id}/{media_source_id}/Attachments/-1"),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn video_attachments_should_validate_persisted_source_and_attachment_index() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        persisted_attachment_case(config, &root, "video-attachments-owner", expected_engine).await
    })
    .await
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
        eprintln!("skipping PostgreSQL video attachments smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_video_attachments_{}",
        uuid::Uuid::now_v7().simple()
    );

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

async fn persisted_attachment_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let (movie_id, media_source_id) = seed_movie_with_attachment(&app, &token, root)?;
    let router = router(app);

    assert_eq!(
        get_status(
            router.clone(),
            &format!("/Videos/{movie_id}/{media_source_id}/Attachments/3"),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(
            router.clone(),
            &format!(
                "/Videos/{}/{media_source_id}/Attachments/3",
                uuid::Uuid::now_v7()
            ),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(
            router,
            &format!("/Videos/{movie_id}/{media_source_id}/Attachments/99"),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
