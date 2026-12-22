use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::ids::{MediaSourceId, MovieId};
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::model::LibraryBrowsePage;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Owner Web".to_string(),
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
        duration_ms: Some(180_000),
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
        frame_rate: Some(24.0),
        bitrate_bps: Some(2_500_000),
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn lyrics_routes_should_require_auth_and_report_absent_provider_honestly() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        lyrics_absent_provider_case(config, expected_engine).await
    })
    .await
}

async fn lyrics_absent_provider_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "lyrics-compat")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    let item_id = MovieId::new().to_string();

    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Audio/{item_id}/Lyrics"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let invalid = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Audio/not-a-uuid/Lyrics")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

    for (method, uri) in [
        (Method::GET, format!("/Audio/{item_id}/Lyrics")),
        (
            Method::POST,
            format!("/Audio/{item_id}/Lyrics?fileName=test.lrc"),
        ),
        (Method::DELETE, format!("/Audio/{item_id}/Lyrics")),
        (Method::GET, format!("/Audio/{item_id}/RemoteSearch/Lyrics")),
        (
            Method::POST,
            format!("/Audio/{item_id}/RemoteSearch/Lyrics/provider-id"),
        ),
        (Method::GET, "/Providers/Lyrics/provider-id".to_string()),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from("lyrics"))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn lyrics_routes_should_read_upload_and_delete_local_sidecars() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        lyrics_sidecar_case(config, &root, expected_engine).await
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
        eprintln!("skipping PostgreSQL lyrics smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_lyrics_{}", uuid::Uuid::now_v7().simple());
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

async fn lyrics_sidecar_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "lyrics-sidecar")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let library_path = media_root.join("movies");
    let relative_media = "Arrival (2016).mp4";
    create_media_file(&library_path, relative_media, b"movie bytes")?;
    std::fs::write(
        library_path.join(relative_media).with_extension("lrc"),
        "[00:01.50]First line\n[00:02.00]Second line\n",
    )?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(&app)?;
    let mut media_source_id = None;
    for candidate in app.library_ingest_candidates(&actor, Some(root.id))? {
        media_source_id = Some(candidate.media_source.id);
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let movie_id = app
        .movies(&actor, LibraryBrowsePage::default())?
        .nodes
        .into_iter()
        .next()
        .expect("resolved movie")
        .id
        .to_string();
    let media_source_id = media_source_id.expect("media source id");
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let lyrics = get_json(
        router.clone(),
        &format!("/Audio/{movie_id}/Lyrics"),
        Some(&token),
    )
    .await?;
    assert_eq!(lyrics["Lyrics"][0]["Text"], "First line");
    assert_eq!(lyrics["Lyrics"][0]["Start"], 15_000_000);
    assert_eq!(lyrics["Lyrics"][1]["Text"], "Second line");

    let remote = get_json(
        router.clone(),
        &format!("/Audio/{movie_id}/RemoteSearch/Lyrics"),
        Some(&token),
    )
    .await?;
    assert_eq!(remote.as_array().map(Vec::len), Some(0));

    let upload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Audio/{movie_id}/Lyrics?fileName=manual.txt"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from("Manual one\nManual two"))?,
        )
        .await?;
    assert_eq!(upload_response.status(), StatusCode::OK);
    let upload_body = axum::body::to_bytes(upload_response.into_body(), 8192).await?;
    let uploaded: Value = serde_json::from_slice(&upload_body)?;
    assert_eq!(uploaded["Lyrics"][0]["Text"], "Manual one");
    assert!(uploaded["Lyrics"][0]["Start"].is_null());

    let delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Audio/{movie_id}/Lyrics"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);
    assert!(!lyric_sidecar_exists(media_root, media_source_id, "lrc"));
    assert!(!lyric_sidecar_exists(media_root, media_source_id, "txt"));

    let missing_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Audio/{movie_id}/Lyrics"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

async fn get_json(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<serde_json::Value> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router.oneshot(builder.body(Body::empty())?).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 8192).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn lyric_sidecar_exists(
    root: &std::path::Path,
    _media_source_id: MediaSourceId,
    extension: &str,
) -> bool {
    root.join("movies")
        .join("Arrival (2016).mp4")
        .with_extension(extension)
        .exists()
}
