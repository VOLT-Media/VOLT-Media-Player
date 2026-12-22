use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::json;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_model::playback::state::PlaybackState;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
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

/// An FFmpeg that never produces a segment, so the session stays in its starting state.
#[cfg(unix)]
fn stalled_ffmpeg(root: &std::path::Path) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("stalled-ffmpeg.sh");
    std::fs::write(
        &path,
        concat!(
            "#!/bin/sh\n",
            "case \"$1\" in\n",
            "  -version) echo 'ffmpeg version test-build' ;;\n",
            "  -encoders) echo ' V..... libx264'; echo ' A..... aac ' ;;\n",
            "  -muxers) echo ' E hls' ;;\n",
            "  -h) echo 'hls muxer supports fmp4' ;;\n",
            "  *) case \"$*\" in *.m3u8*) exec sleep 60 ;; esac ;;\n",
            "esac\n",
        ),
    )?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    Ok(path)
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
        duration_ms: Some(210_000),
        container: Some("mp4".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("High".to_string()),
        video_level: Some("4.1".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: None,
        video_display_aspect_ratio: None,
        video_is_anamorphic: None,
        video_chroma_subsampling: None,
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
        bitrate_bps: Some(256_000),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn seed_movie(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"volt movie bytes")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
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

#[tokio::test(flavor = "multi_thread")]
async fn playstate_routes_should_start_update_ping_and_stop_playback() -> Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    run_datastore_case(|mut config, root, expected_engine| async move {
        #[cfg(unix)]
        {
            config.media_ffmpeg_path = Some(stalled_ffmpeg(&root)?);
        }
        playstate_routes_case(config, &root, expected_engine).await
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
        eprintln!("skipping PostgreSQL playstate smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_playstate_{}", uuid::Uuid::now_v7().simple());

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

async fn playstate_routes_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "playstate-compat")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let movie_id = seed_movie(&app, &token, root)?;
    let router = router(app.clone());

    let started = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "ItemId": movie_id,
                    "PositionTicks": 120_000_000
                }))?))?,
        )
        .await?;
    assert_eq!(started.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert_eq!(active.len(), 1);
    let session_id = active[0].session.id;
    assert_eq!(active[0].session.item_id, movie_id);
    assert_eq!(active[0].session.position_ms, 12_000);
    assert_eq!(active[0].session.state, PlaybackState::Starting);

    let progressed = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing/Progress")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "PlaySessionId": session_id.to_string(),
                    "PositionTicks": 420_000_000,
                    "IsPaused": true,
                    "IsMuted": true,
                    "VolumeLevel": 44
                }))?))?,
        )
        .await?;
    assert_eq!(progressed.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].session.id, session_id);
    assert_eq!(active[0].session.position_ms, 42_000);
    // Progress must not mark a stream ready before its worker is; the pause is kept separately.
    assert_eq!(active[0].session.state, PlaybackState::Starting);
    assert!(active[0].session.is_paused);
    assert!(active[0].session.is_muted);
    assert_eq!(active[0].session.volume_level, Some(44));

    let pinged = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Sessions/Playing/Ping?playSessionId={session_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(pinged.status(), StatusCode::NO_CONTENT);

    let stopped = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing/Stopped")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "PlaySessionId": session_id.to_string(),
                    "PositionTicks": 900_000_000
                }))?))?,
        )
        .await?;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert!(active.is_empty());

    let legacy_started = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/PlayingItems/{movie_id}?PositionTicks=150000000"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_started.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert_eq!(active.len(), 1);
    let legacy_session_id = active[0].session.id;
    assert_eq!(active[0].session.position_ms, 15_000);
    assert_eq!(active[0].session.state, PlaybackState::Starting);

    let legacy_progressed = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/PlayingItems/{movie_id}/Progress?PlaySessionId={legacy_session_id}&PositionTicks=330000000&IsPaused=false&VolumeLevel=33"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_progressed.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].session.id, legacy_session_id);
    assert_eq!(active[0].session.position_ms, 33_000);
    assert_eq!(active[0].session.state, PlaybackState::Starting);
    assert!(!active[0].session.is_paused);
    assert_eq!(active[0].session.volume_level, Some(33));

    let legacy_stopped = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/PlayingItems/{movie_id}?PlaySessionId={legacy_session_id}&PositionTicks=440000000"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_stopped.status(), StatusCode::NO_CONTENT);

    let active = app.active_playback_sessions(&actor, true, None)?;
    assert!(active.is_empty());
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
