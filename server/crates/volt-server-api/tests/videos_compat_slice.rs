use std::{fs, future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, LOCATION};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::{AssignableRole, LibraryAction, ScopedResourceKind};
use volt_model::identity::ids::{LibraryId, MediaSourceId, MovieId, PlaybackSessionId};
use volt_model::identity::policy::UserPolicy;
use volt_model::library::{
    MediaAudioTrack, MediaSourceTechnicalDetails, MediaSubtitleTrack, SubtitleDeliveryKind,
};
use volt_server_api::build_router;
use volt_server_core::identity::model::{
    CreateUserCommand, DeviceRegistration, GrantScopedEntitlementCommand, ScopedEntitlement,
    SignInCommand,
};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

/// One runtime for all direct database work. A pooled PostgreSQL connection stops answering once
/// the runtime that opened it is gone, so a runtime per call would break the next test step.
fn sql_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("test database runtime")
    });
    &RUNTIME
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-api-videos-sql".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("videos datastore thread panicked"))?;
    }

    sql_runtime().block_on(future)
}

fn sign_in_owner(app: &App, client_device_id: &str) -> Result<String> {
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

fn seed_movie_with_source(
    app: &App,
    database_path: &std::path::Path,
    media_id: &str,
    file_name: &str,
    container: &str,
    audio_codec: &str,
) -> Result<String> {
    let root_path = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("library");
    fs::create_dir_all(&root_path)?;
    let file_path = root_path.join(file_name);
    fs::write(&file_path, b"volt-test-video")?;
    let root = app.add_library_root(
        &app.system_actor(),
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path.display().to_string(),
            collection_type: None,
        },
    )?;

    let movie_id: MovieId = media_id.parse()?;
    let media_source_id = MediaSourceId::new();
    let technical_details = MediaSourceTechnicalDetails {
        duration_ms: Some(600_000),
        container: Some(container.to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("high".to_string()),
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
        bitrate_bps: Some(8_500_000),
        audio_tracks: vec![MediaAudioTrack {
            stream_index: 1,
            codec: Some(audio_codec.to_string()),
            profile: None,
            language: Some("eng".to_string()),
            channels: Some(2),
            bitrate_bps: Some(192_000),
            sample_rate_hz: Some(48_000),
            bit_depth: Some(16),
            channel_layout: Some("stereo".to_string()),
            is_default: true,
            title: None,
        }],
        subtitle_tracks: vec![MediaSubtitleTrack {
            stream_index: 2,
            codec: Some("subrip".to_string()),
            language: Some("eng".to_string()),
            is_default: true,
            is_forced: false,
            is_sdh: false,
            title: Some("English".to_string()),
            delivery_kind: SubtitleDeliveryKind::EmbeddedText,
        }],
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    };
    let details_json = serde_json::to_string(&technical_details)?;
    let audio_tracks_json = serde_json::to_string(&technical_details.audio_tracks)?;
    let subtitle_tracks_json = serde_json::to_string(&technical_details.subtitle_tracks)?;

    let movie_id_text = movie_id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let root_id_text = root.id.to_string();
    let file_path_text = file_path.display().to_string();
    let file_name = file_name.to_string();
    let display_name = file_name.clone();
    let container = container.to_string();
    let file_size_bytes = i64::try_from(fs::metadata(&file_path)?.len())?;
    let artifact_dir = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("artifacts")
        .join("subtitles")
        .join(media_source_id.to_string());
    fs::create_dir_all(&artifact_dir)?;
    let artifact_path = artifact_dir.join("2.vtt");
    fs::write(
        &artifact_path,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n",
    )?;
    let artifact_path_text = artifact_path.display().to_string();
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_for_source = movie_id_text.clone();
        let root_id_for_source = root_id_text.clone();
        let details_json = details_json.clone();
        let audio_tracks_json = audio_tracks_json.clone();
        let subtitle_tracks_json = subtitle_tracks_json.clone();
        let media_source_id_for_artifact = media_source_id_text.clone();
        let source_path_for_artifact = file_path_text.clone();
        let artifact_path_for_artifact = artifact_path_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Arrival', 'First contact.', 2016, 1, ?3, ?3)",
            )
            .bind(movie_id_text.clone())
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    ?1, ?2, 'movie', ?3, ?4, ?5, ?6, ?7, ?8, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, ?9, 600000, ?10, 'h264', 'high', '4.1', 8, '4:2:0',
                    1920, 1080, 24.0, 8500000, ?11, ?12, ?13, ?13, ?13, null
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_for_source)
            .bind(movie_id_for_source)
            .bind(file_path_text)
            .bind(file_name)
            .bind(display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(details_json)
            .bind(container)
            .bind(audio_tracks_json)
            .bind(subtitle_tracks_json)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    ?1, 2, 'sig-arrival', ?2, 'subrip', 'eng', 'English', 1, 0, 0, 'embedded_text',
                    'ready', 'vtt', ?3, null, ?4, null
                )
                ",
            )
            .bind(media_source_id_for_artifact)
            .bind(source_path_for_artifact)
            .bind(artifact_path_for_artifact)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Arrival', 'First contact.', 2016, true, $3, $3)",
            )
            .bind(&movie_id_text)
            .bind(&root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    $1, $2, 'movie', $3, $4, $5, $6, $7, $8, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, $9, 600000, $10, 'h264', 'high', '4.1', 8, '4:2:0',
                    1920, 1080, 24.0, 8500000, $11, $12, $13, $13, $13, null
                )",
            )
            .bind(&media_source_id_text)
            .bind(&root_id_text)
            .bind(&movie_id_text)
            .bind(&file_path_text)
            .bind(&file_name)
            .bind(&display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(&details_json)
            .bind(&container)
            .bind(&audio_tracks_json)
            .bind(&subtitle_tracks_json)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    $1, 2, 'sig-arrival', $2, 'subrip', 'eng', 'English', true, false, false, 'embedded_text',
                    'ready', 'vtt', $3, null, $4, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(&file_path_text)
            .bind(&artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok(movie_id.to_string())
}

fn seed_movie_with_source_in_root(
    app: &App,
    root_id: LibraryId,
    root_path: &std::path::Path,
    media_id: MovieId,
    file_name: &str,
    title: &str,
    signature: &str,
) -> Result<String> {
    fs::create_dir_all(root_path)?;
    let file_path = root_path.join(file_name);
    fs::write(&file_path, b"volt-test-video")?;

    let media_source_id = MediaSourceId::new();
    let movie_id_text = media_id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let root_id_text = root_id.to_string();
    let file_path_text = file_path.display().to_string();
    let file_name = file_name.to_string();
    let display_name = file_name.clone();
    let file_size_bytes = i64::try_from(fs::metadata(&file_path)?.len())?;
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let title = title.to_string();
        let signature = signature.to_string();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, ?3, 'Alternate version.', 2016, 1, ?4, ?4)",
            )
            .bind(movie_id_text.clone())
            .bind(root_id_text.clone())
            .bind(title)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status, probe_status,
                    audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms
                ) values (
                    ?1, ?2, 'movie', ?3, ?4, ?5, ?6, ?7, ?8, 'test', ?9, ?9,
                    'available', 'ready', '[]', '[]', ?10, ?10, ?10
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_text)
            .bind(movie_id_text)
            .bind(file_path_text)
            .bind(file_name)
            .bind(display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(signature)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        let title = title.to_string();
        let signature = signature.to_string();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, $3, 'Alternate version.', 2016, true, $4, $4)",
            )
            .bind(&movie_id_text)
            .bind(&root_id_text)
            .bind(&title)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status, probe_status,
                    audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms
                ) values (
                    $1, $2, 'movie', $3, $4, $5, $6, $7, $8, 'test', $9, $9,
                    'available', 'ready', '[]', '[]', $10, $10, $10
                )",
            )
            .bind(&media_source_id_text)
            .bind(&root_id_text)
            .bind(&movie_id_text)
            .bind(&file_path_text)
            .bind(&file_name)
            .bind(&display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(&signature)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok(media_id.to_string())
}

#[cfg(unix)]
fn fake_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("fake-ffmpeg.sh");
    fs::write(
        &path,
        "#!/bin/sh\ncase \"$1\" in\n  -version)\n    echo \"ffmpeg version test-build\"\n    ;;\n  -encoders)\n    echo \" V..... libx264\"\n    echo \" A..... aac \"\n    echo \" S..... webvtt \"\n    ;;\n  -muxers)\n    echo \" E hls\"\n    ;;\n  -h)\n    echo \"hls muxer supports fmp4\"\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n",
    )?;
    let mut permissions = fs::metadata(&path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions)?;
    Ok(path)
}

fn media_lease_id_from_location(location: &str) -> Result<String> {
    let remainder = location
        .strip_prefix("/media/receivers/")
        .ok_or_else(|| anyhow::anyhow!("location should point at a media lease"))?;
    let (lease_id, _) = remainder
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("media lease location should include a lease route"))?;
    Ok(lease_id.to_string())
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
        eprintln!("skipping PostgreSQL video compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_videos_compat_{}", uuid::Uuid::now_v7().simple());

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

#[tokio::test(flavor = "multi_thread")]
async fn video_additional_parts_should_return_empty_query_result_for_known_video() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        video_additional_parts_case(config, &root, expected_engine).await
    })
    .await
}

async fn video_additional_parts_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "web-additional-parts")?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let user_id = actor
        .user_id()
        .ok_or_else(|| anyhow::anyhow!("owner access token should have a user id"))?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "additional-parts.mp4",
        "mp4",
        "aac",
    )?;

    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/AdditionalParts?UserId={user_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["Items"].as_array().map(Vec::len), Some(0));
    assert_eq!(json["TotalRecordCount"], 0);
    assert_eq!(json["StartIndex"], 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_info_should_return_session_id_that_video_stream_route_reuses() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        playback_info_stream_reuse_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn video_stream_should_allow_playback_when_download_is_disabled() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        video_stream_should_allow_playback_when_download_is_disabled_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn video_merge_versions_should_move_secondary_sources_to_primary() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        video_merge_versions_case(config, &root, expected_engine).await
    })
    .await
}

async fn video_merge_versions_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "web-merge-versions")?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let primary_id = MovieId::new();
    seed_movie_with_source(
        &app,
        &database_path,
        &primary_id.to_string(),
        "arrival-1080p.mp4",
        "mp4",
        "aac",
    )?;
    let roots = app.library_roots(&app.system_actor())?;
    let root = roots
        .first()
        .ok_or_else(|| anyhow::anyhow!("merge fixture should create a root"))?;
    let secondary_id = MovieId::new();
    seed_movie_with_source_in_root(
        &app,
        root.id,
        std::path::Path::new(&root.path),
        secondary_id,
        "arrival-2160p.mkv",
        "Arrival 4K",
        "sig-arrival-4k",
    )?;

    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/MergeVersions?Ids={primary_id}"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Videos/MergeVersions?Ids={primary_id},{secondary_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let primary = app
        .movie(&actor, primary_id)?
        .ok_or_else(|| anyhow::anyhow!("primary movie should remain visible"))?;
    assert_eq!(primary.media_sources.len(), 2);
    assert!(
        primary
            .media_sources
            .iter()
            .any(|source| source.path.ends_with("arrival-2160p.mkv"))
    );
    let secondary = app
        .movie(&actor, secondary_id)?
        .ok_or_else(|| anyhow::anyhow!("secondary movie row should still exist"))?;
    assert!(secondary.media_sources.is_empty());

    let delete_response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Videos/{secondary_id}/AlternateSources"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);

    let primary = app
        .movie(&actor, primary_id)?
        .ok_or_else(|| anyhow::anyhow!("primary movie should remain visible after unlink"))?;
    assert_eq!(primary.media_sources.len(), 1);
    assert!(
        primary
            .media_sources
            .iter()
            .any(|source| source.path.ends_with("arrival-1080p.mp4"))
    );
    let secondary = app
        .movie(&actor, secondary_id)?
        .ok_or_else(|| anyhow::anyhow!("secondary movie should be visible after unlink"))?;
    assert_eq!(secondary.media_sources.len(), 1);
    assert!(
        secondary
            .media_sources
            .iter()
            .any(|source| source.path.ends_with("arrival-2160p.mkv"))
    );
    Ok(())
}

async fn playback_info_stream_reuse_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "web-owner")?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "arrival-2016.mp4",
        "mp4",
        "aac",
    )?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/PlaybackInfo"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let media_source = &json["MediaSources"][0];
    assert_eq!(media_source["Protocol"], "File");
    assert_eq!(
        media_source["Path"],
        root.join("library")
            .join("arrival-2016.mp4")
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(media_source["Container"], "mp4");
    assert_eq!(media_source["Size"], 15);
    assert_eq!(media_source["ETag"], "sig-arrival");
    assert_eq!(media_source["RunTimeTicks"], 6_000_000_000_i64);
    assert_eq!(media_source["Bitrate"], 8_500_000);
    assert_eq!(media_source["VideoType"], "VideoFile");
    assert_eq!(media_source["IsRemote"], false);
    assert_eq!(media_source["ReadAtNativeFramerate"], false);
    assert_eq!(media_source["HasSegments"], false);
    let media_streams = json["MediaSources"][0]["MediaStreams"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("PlaybackInfo should include MediaStreams"))?;
    assert!(media_streams.iter().any(|stream| {
        stream["Type"] == "Video"
            && stream["Index"] == 0
            && stream["Codec"] == "h264"
            && stream["Width"] == 1920
            && stream["Height"] == 1080
            && stream["BitRate"] == 8_500_000
            && stream["AverageFrameRate"] == 24.0
    }));
    assert!(media_streams.iter().any(|stream| {
        stream["Type"] == "Audio"
            && stream["Index"] == 1
            && stream["Codec"] == "aac"
            && stream["Language"] == "eng"
            && stream["Channels"] == 2
    }));
    assert!(media_streams.iter().any(|stream| {
        stream["Type"] == "Subtitle"
            && stream["Index"] == 2
            && stream["Codec"] == "subrip"
            && stream["Language"] == "eng"
            && stream["IsDefault"] == true
    }));
    let play_session_id = json["PlaySessionId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("PlaybackInfo should return PlaySessionId"))?;
    let playback_session_id: PlaybackSessionId = play_session_id.parse()?;
    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(active_sessions.iter().any(|session| {
        session.session.id == playback_session_id && session.session.item_id == movie_id
    }));
    let media_source_id = media_source["Id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("PlaybackInfo should return media source id"))?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/stream?PlaySessionId={play_session_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("stream route should redirect"))?
        .to_str()?;
    assert!(location.starts_with("/media/receivers/"));
    assert!(location.ends_with("/file"));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/stream.mp4?PlaySessionId={play_session_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("stream container route should redirect"))?
        .to_str()?;
    assert!(location.starts_with("/media/receivers/"));
    assert!(location.ends_with("/file"));

    // The app's video player opens that address without a token or an approved client.
    let file = router
        .clone()
        .oneshot(Request::builder().uri(location).body(Body::empty())?)
        .await?;
    assert_eq!(file.status(), StatusCode::OK);

    let open_live_stream_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/LiveStreams/Open")
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "itemId": &movie_id,
                    "mediaSourceId": media_source_id,
                    "openToken": "compat-open",
                    "playSessionId": play_session_id,
                    "startTimeTicks": 120_000_000i64
                }))?))?,
        )
        .await?;
    assert_eq!(open_live_stream_response.status(), StatusCode::OK);
    let open_live_stream_body = to_bytes(open_live_stream_response.into_body(), 8192).await?;
    let live_stream: Value = serde_json::from_slice(&open_live_stream_body)?;
    let live_media_source = &live_stream["MediaSource"];
    assert_eq!(live_media_source["Id"], media_source_id);
    assert_eq!(live_media_source["OpenToken"], "compat-open");
    assert_eq!(live_media_source["Path"], media_source["Path"]);
    assert_eq!(live_media_source["RequiresOpening"], false);
    assert_eq!(live_media_source["RequiresClosing"], false);
    let live_stream_id = live_media_source["LiveStreamId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Open live stream should return LiveStreamId"))?;
    assert_eq!(live_stream_id, play_session_id);
    let live_playback_session_id: PlaybackSessionId = live_stream_id.parse()?;
    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(active_sessions.iter().any(|session| {
        session.session.id == live_playback_session_id && session.session.item_id == movie_id
    }));

    let close_live_stream_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/LiveStreams/Close?LiveStreamId={live_stream_id}"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(close_live_stream_response.status(), StatusCode::NO_CONTENT);
    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(
        !active_sessions
            .iter()
            .any(|session| session.session.id == live_playback_session_id)
    );

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Videos/ActiveEncodings?DeviceId=web-owner&PlaySessionId={play_session_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(!active_sessions.iter().any(|session| {
        session.session.id == playback_session_id && session.session.item_id == movie_id
    }));
    Ok(())
}

async fn video_stream_should_allow_playback_when_download_is_disabled_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let _owner_token = sign_in_owner(&app, "web-video-policy-owner")?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "play-only.mp4",
        "mp4",
        "aac",
    )?;
    let root_id = app
        .library_roots(&app.system_actor())?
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
        entitlement: ScopedEntitlement::Library(LibraryAction::Play),
    })?;

    let viewer_auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-video-policy-viewer".to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Videos/{movie_id}/stream"))
                .header(
                    AUTHORIZATION,
                    format!("Bearer {}", viewer_auth.access_token),
                )
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("video stream route should redirect"))?
        .to_str()?;
    assert!(location.starts_with("/media/receivers/"));
    assert!(location.ends_with("/file"));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Videos/{movie_id}/stream.mp4"))
                .header(
                    AUTHORIZATION,
                    format!("Bearer {}", viewer_auth.access_token),
                )
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Download"))
                .header(
                    AUTHORIZATION,
                    format!("Bearer {}", viewer_auth.access_token),
                )
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn jellyfin_playstate_routes_should_record_start_progress_and_stop() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        jellyfin_playstate_routes_case(config, &root, expected_engine).await
    })
    .await
}

async fn jellyfin_playstate_routes_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "video-playstate")?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let user_id = actor
        .user_id()
        .ok_or_else(|| anyhow::anyhow!("authenticated owner should have user id"))?
        .to_string();
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "arrival-playstate.mp4",
        "mp4",
        "aac",
    )?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/PlayingItems/{movie_id}?PositionTicks=100000000"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    let session = active_sessions
        .iter()
        .find(|session| session.session.item_id == movie_id)
        .ok_or_else(|| anyhow::anyhow!("legacy playstate start should create session"))?;
    assert_eq!(session.session.position_ms, 10_000);
    let play_session_id = session.session.id.to_string();

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing")
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "ItemId": movie_id,
                    "PlaySessionId": play_session_id,
                    "PositionTicks": 123_450_000i64,
                    "IsPaused": true,
                    "IsMuted": false,
                    "VolumeLevel": 44
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    let session = active_sessions
        .iter()
        .find(|session| session.session.id.to_string() == play_session_id)
        .ok_or_else(|| anyhow::anyhow!("session should remain active after start report"))?;
    assert_eq!(session.session.position_ms, 12_345);
    assert!(session.session.is_paused);
    assert_eq!(session.session.volume_level, Some(44));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Users/{user_id}/PlayingItems/{movie_id}/Progress?PlaySessionId={play_session_id}&PositionTicks=234560000&IsPaused=false&IsMuted=true&VolumeLevel=55"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    let session = active_sessions
        .iter()
        .find(|session| session.session.id.to_string() == play_session_id)
        .ok_or_else(|| anyhow::anyhow!("session should remain active after progress report"))?;
    assert_eq!(session.session.position_ms, 23_456);
    assert!(!session.session.is_paused);
    assert!(session.session.is_muted);
    assert_eq!(session.session.volume_level, Some(55));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Users/{user_id}/PlayingItems/{movie_id}?PlaySessionId={play_session_id}&PositionTicks=345670000"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(
        !active_sessions
            .iter()
            .any(|session| session.session.id.to_string() == play_session_id)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn active_encoding_stop_should_stop_matching_session() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        active_encoding_stop_case(config, &root, expected_engine).await
    })
    .await
}

async fn active_encoding_stop_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "video-active-encoding")?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "arrival-2016.mp4",
        "mp4",
        "aac",
    )?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/PlaybackInfo"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let play_session_id = json["PlaySessionId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("PlaybackInfo should return PlaySessionId"))?;
    let playback_session_id: PlaybackSessionId = play_session_id.parse()?;

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Videos/ActiveEncodings?DeviceId=video-active-encoding&PlaySessionId={play_session_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let active_sessions = app.active_playback_sessions(&actor, false, None)?;
    assert!(!active_sessions.iter().any(|session| {
        session.session.id == playback_session_id && session.session.item_id == movie_id
    }));
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn playback_info_hls_url_should_redirect_to_master_manifest_lease() -> Result<()> {
    run_datastore_case(|mut config, root, expected_engine| async move {
        config.media_ffmpeg_path = Some(fake_ffmpeg_binary(&root)?);
        playback_info_hls_url_case(config, &root, expected_engine).await
    })
    .await
}

#[cfg(unix)]
async fn playback_info_hls_url_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "web-hls")?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "arrival-2016.mkv",
        "mkv",
        "aac",
    )?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let playback_info_body = serde_json::to_vec(&serde_json::json!({
        "StartTimeTicks": 123_450_000_i64,
        // The server can send this file as is, so ask for HLS the way Jellyfin clients do.
        "EnableDirectPlay": false,
        "EnableDirectStream": false
    }))?;
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/PlaybackInfo"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(playback_info_body))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let transcoding_url = json["MediaSources"][0]["TranscodingUrl"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("HLS PlaybackInfo should return TranscodingUrl"))?;
    assert!(transcoding_url.starts_with(&format!("/Videos/{movie_id}/master.m3u8?")));
    assert!(transcoding_url.contains("PlaySessionId="));
    assert!(transcoding_url.contains("StartTimeTicks=123450000"));
    assert_eq!(json["MediaSources"][0]["SupportsTranscoding"], true);
    assert_eq!(json["MediaSources"][0]["SupportsDirectStream"], false);

    // The address carries its own sign-in, because video players send no headers.
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(transcoding_url)
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("master route should redirect"))?
        .to_str()?;
    assert!(location.starts_with("/media/receivers/"));
    assert!(location.ends_with("/master.m3u8"));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/live.m3u8?PlaySessionId={}",
                    json["PlaySessionId"].as_str().unwrap_or_default()
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let live_location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("live route should redirect"))?
        .to_str()?;
    assert!(live_location.starts_with("/media/receivers/"));
    assert!(live_location.ends_with("/master.m3u8"));
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn legacy_hls_routes_should_redirect_to_lease_playlist_and_segments() -> Result<()> {
    run_datastore_case(|mut config, root, expected_engine| async move {
        config.media_ffmpeg_path = Some(fake_ffmpeg_binary(&root)?);
        legacy_hls_routes_case(config, &root, expected_engine).await
    })
    .await
}

#[cfg(unix)]
async fn legacy_hls_routes_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = sign_in_owner(&app, "web-hls-legacy")?;
    let movie_id = MovieId::new().to_string();
    seed_movie_with_source(
        &app,
        &database_path,
        &movie_id,
        "arrival-2016.mkv",
        "mkv",
        "aac",
    )?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/PlaybackInfo"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"EnableDirectPlay":false,"EnableDirectStream":false}"#,
                ))?,
        )
        .await?;
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let transcoding_url = json["MediaSources"][0]["TranscodingUrl"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("HLS PlaybackInfo should return TranscodingUrl"))?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(transcoding_url)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    let master_location = response
        .headers()
        .get(LOCATION)
        .ok_or_else(|| anyhow::anyhow!("master route should redirect"))?
        .to_str()?;
    let playlist_id = media_lease_id_from_location(master_location)?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Videos/{movie_id}/hls/{playlist_id}/stream.m3u8"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get(LOCATION)
            .ok_or_else(|| anyhow::anyhow!("legacy playlist should redirect"))?
            .to_str()?,
        format!("/media/receivers/{playlist_id}/variant.m3u8")
    );

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/hls/{playlist_id}/segment_00000.m4s"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get(LOCATION)
            .ok_or_else(|| anyhow::anyhow!("legacy segment should redirect"))?
            .to_str()?,
        format!("/media/receivers/{playlist_id}/segments/segment_00000.m4s")
    );

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Videos/{movie_id}/hls/{playlist_id}/0.ts"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get(LOCATION)
            .ok_or_else(|| anyhow::anyhow!("jellyfin legacy segment should redirect"))?
            .to_str()?,
        format!("/media/receivers/{playlist_id}/segments/0.ts")
    );

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Videos/{movie_id}/hls1/{playlist_id}/0.m4s?runtimeTicks=40000000&actualSegmentLengthTicks=40000000"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get(LOCATION)
            .ok_or_else(|| anyhow::anyhow!("hls1 segment should redirect"))?
            .to_str()?,
        format!("/media/receivers/{playlist_id}/segments/0.m4s")
    );
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
