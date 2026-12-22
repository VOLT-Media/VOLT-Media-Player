#[path = "support/datastore.rs"]
mod datastore;

use datastore::run_datastore_future;
use std::fs;

use anyhow::{Context, Result, anyhow};
use tempfile::tempdir;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{MediaSourceId, MovieId, PlaybackSessionId, StreamLeaseId};
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_model::media_runtime::HardwareAccelerationExecutionMode;
use volt_model::playback::model::{
    EndPlaybackSessionInput, PingPlaybackSessionInput, PlaybackAudioCodecSupport,
    PlaybackDecisionInput, PlaybackMethod, PlaybackProfile, PlaybackProgressInput,
    PlaybackVideoCodecSupport, SeekPlaybackInput, StartPlaybackInput,
};
use volt_model::playback::state::PlaybackState;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::playback::service::LeaseAccessError;
use volt_server_core::{App, AppConfig};

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let root = root.to_path_buf();
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

fn app_for_config(config: AppConfig, expected_engine: DatastoreEngine) -> Result<App> {
    let app = App::new(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    Ok(app)
}

fn run_datastore_case<F>(case: F) -> Result<()>
where
    F: Fn(AppConfig, &std::path::Path, DatastoreEngine) -> Result<()>,
{
    run_sqlite_case(|config, root| case(config, root, DatastoreEngine::Sqlite))?;
    run_postgres_case(|config, root| case(config, root, DatastoreEngine::Postgres))
}

fn run_sqlite_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let temp = tempdir()?;
    case(test_config(temp.path().join("volt.sqlite3")), temp.path())
}

fn run_postgres_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL playback core smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = run_datastore_future({
        let raw_url = raw_url.clone();
        async move {
            sqlx::PgPool::connect(&raw_url)
                .await
                .context("connect to postgres admin URL")
        }
    })?;
    let schema = format!("volt_core_playback_{}", uuid::Uuid::now_v7().simple());

    run_datastore_future({
        let admin_pool = admin_pool.clone();
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&admin_pool)
                .await
                .context("create postgres test schema")?;
            Ok(())
        }
    })?;

    let result = (|| {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path())
    })();

    run_datastore_future({
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE"
            )))
            .execute(&admin_pool)
            .await
            .context("drop postgres test schema")?;
            Ok(())
        }
    })?;

    result
}

async fn run_async_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: std::future::Future<Output = Result<()>>,
{
    run_sqlite_async_case(|config, root| case(config, root, DatastoreEngine::Sqlite)).await?;
    run_postgres_async_case(|config, root| case(config, root, DatastoreEngine::Postgres)).await
}

async fn run_sqlite_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    let root = temp.path().to_path_buf();
    case(test_config(root.join("volt.sqlite3")), root).await
}

async fn run_postgres_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL playback core smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_core_playback_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result = {
        let temp = tempdir()?;
        let root = temp.path().to_path_buf();
        let mut config = test_config(root.join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, root).await
    };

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

fn seed_direct_play_movie(
    app: &App,
    database_path: &std::path::Path,
    media_id: &str,
) -> Result<String> {
    seed_movie_with_source(
        app,
        database_path,
        media_id,
        "arrival-2016.mp4",
        "Arrival (2016).mp4",
        "mp4",
        "h264",
        "aac",
    )
}

fn seed_hls_remux_movie(
    app: &App,
    database_path: &std::path::Path,
    media_id: &str,
) -> Result<String> {
    seed_movie_with_source(
        app,
        database_path,
        media_id,
        "arrival-2016.mkv",
        "Arrival (2016).mkv",
        "mkv",
        "h264",
        "aac",
    )
}

fn seed_hls_transcode_movie(
    app: &App,
    database_path: &std::path::Path,
    media_id: &str,
) -> Result<String> {
    seed_movie_with_source(
        app,
        database_path,
        media_id,
        "arrival-2016.mkv",
        "Arrival (2016).mkv",
        "mkv",
        "mpeg2video",
        "ac3",
    )
}

fn seed_movie_with_source(
    app: &App,
    database_path: &std::path::Path,
    media_id: &str,
    file_name: &str,
    display_name: &str,
    container: &str,
    video_codec: &str,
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
    let now_ms = 1_u64;
    let technical_details = MediaSourceTechnicalDetails {
        duration_ms: Some(600_000),
        container: Some(container.to_string()),
        video_codec: Some(video_codec.to_string()),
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
        subtitle_tracks: Vec::new(),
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
    let display_name = display_name.to_string();
    let container = container.to_string();
    let file_size_bytes = i64::try_from(fs::metadata(&file_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_text_for_source = movie_id_text.clone();
        let root_id_text_for_source = root_id_text.clone();
        let details_json = details_json.clone();
        let audio_tracks_json = audio_tracks_json.clone();
        let subtitle_tracks_json = subtitle_tracks_json.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Arrival', 'First contact.', 2016, 1, ?3, ?3)",
            )
            .bind(movie_id_text)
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
            .bind(root_id_text_for_source)
            .bind(movie_id_text_for_source)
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
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }
    Ok(movie_id.to_string())
}

/// Adds another file to a seeded movie: the same details, at another size and codec.
fn add_version(
    app: &App,
    movie_id: &str,
    file_name: &str,
    size: (u32, u32),
    video_codec: &str,
    audio_stream_index: u32,
) -> Result<MediaSourceId> {
    const DETAILS: &str = "select technical_details_json from media_sources where owner_id = $1 limit 1";
    const INSERT: &str = "
        insert into media_sources (
            media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
            display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
            source_signature_value, file_signature, availability_status, probe_status,
            technical_details_json, audio_tracks_json, subtitle_tracks_json,
            created_at_ms, updated_at_ms, last_seen_at_ms
        )
        select $1, library_root_id, owner_kind, owner_id, $2, $2, $2, file_size_bytes,
               modified_at_ms, source_signature_scheme, $2, $2, availability_status, probe_status,
               $3, audio_tracks_json, subtitle_tracks_json,
               created_at_ms + 1, updated_at_ms, last_seen_at_ms
          from media_sources where owner_id = $4 order by created_at_ms limit 1";
    let id = MediaSourceId::new();
    let (movie_id, file_name) = (movie_id.to_string(), file_name.to_string());
    let video_codec = video_codec.to_string();
    let edit = move |json: String| -> Result<String> {
        let mut details: MediaSourceTechnicalDetails = serde_json::from_str(&json)?;
        (details.width, details.height) = (Some(size.0), Some(size.1));
        details.video_codec = Some(video_codec);
        details.audio_tracks[0].stream_index = audio_stream_index;
        Ok(serde_json::to_string(&details)?)
    };
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            let json: String = sqlx::query_scalar(DETAILS).bind(&movie_id).fetch_one(&pool).await?;
            sqlx::query(INSERT)
                .bind(id.to_string())
                .bind(file_name)
                .bind(edit(json)?)
                .bind(movie_id)
                .execute(&pool)
                .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            let json: String = sqlx::query_scalar(DETAILS).bind(&movie_id).fetch_one(&pool).await?;
            sqlx::query(INSERT)
                .bind(id.to_string())
                .bind(file_name)
                .bind(edit(json)?)
                .bind(movie_id)
                .execute(&pool)
                .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }
    Ok(id)
}

fn load_media_source_id_for_movie(app: &App, movie_id: &str) -> Result<MediaSourceId> {
    let movie_id = movie_id.to_string();
    let value = if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            let value: String = sqlx::query_scalar(
                "
                select media_source_id
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = ?1
                limit 1
                ",
            )
            .bind(movie_id)
            .fetch_one(&pool)
            .await?;
            Ok(value)
        })?
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            let value: String = sqlx::query_scalar(
                "
                select media_source_id
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = $1
                limit 1
                ",
            )
            .bind(movie_id)
            .fetch_one(&pool)
            .await?;
            Ok(value)
        })?
    } else {
        anyhow::bail!("no active datastore service");
    };
    value.parse().map_err(anyhow::Error::from)
}

fn load_work_directory_for_lease(
    app: &App,
    lease_id: &volt_model::identity::ids::StreamLeaseId,
) -> Result<String> {
    let lease_id = lease_id.to_string();
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            let value: String = sqlx::query_scalar(
                "
                select work_directory
                from stream_leases
                where stream_lease_id = ?1
                limit 1
                ",
            )
            .bind(lease_id)
            .fetch_one(&pool)
            .await?;
            Ok(value)
        })
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            let value: String = sqlx::query_scalar(
                "
                select work_directory
                from stream_leases
                where stream_lease_id = $1
                limit 1
                ",
            )
            .bind(lease_id)
            .fetch_one(&pool)
            .await?;
            Ok(value)
        })
    } else {
        anyhow::bail!("no active datastore service");
    }
}

fn seed_seek_artifact(
    app: &App,
    media_source_id: MediaSourceId,
    seek_points_ms: &[u64],
) -> Result<()> {
    let media_source_id = media_source_id.to_string();
    let seek_points_ms_json = serde_json::to_string(seek_points_ms)?;
    let first_keyframe_ms = seek_points_ms
        .first()
        .copied()
        .map(i64::try_from)
        .transpose()?;
    let last_keyframe_ms = seek_points_ms
        .last()
        .copied()
        .map(i64::try_from)
        .transpose()?;
    let max_keyframe_gap_ms = i64::try_from(
        seek_points_ms
            .windows(2)
            .map(|window| window[1].saturating_sub(window[0]))
            .max()
            .unwrap_or(0),
    )?;
    let now_ms = 10_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                insert into seek_artifacts (
                    media_source_id,
                    source_revision,
                    container,
                    status,
                    seek_points_ms_json,
                    first_keyframe_ms,
                    last_keyframe_ms,
                    max_keyframe_gap_ms,
                    failure_summary,
                    updated_at_ms,
                    failed_at_ms
                ) values (?1, 'sig-arrival', 'mkv', 'ready', ?2, ?3, ?4, ?5, null, ?6, null)
                on conflict(media_source_id) do update set
                    status = excluded.status,
                    seek_points_ms_json = excluded.seek_points_ms_json,
                    first_keyframe_ms = excluded.first_keyframe_ms,
                    last_keyframe_ms = excluded.last_keyframe_ms,
                    max_keyframe_gap_ms = excluded.max_keyframe_gap_ms,
                    updated_at_ms = excluded.updated_at_ms
                ",
            )
            .bind(media_source_id)
            .bind(seek_points_ms_json)
            .bind(first_keyframe_ms)
            .bind(last_keyframe_ms)
            .bind(max_keyframe_gap_ms)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                insert into seek_artifacts (
                    media_source_id,
                    source_revision,
                    container,
                    status,
                    seek_points_ms_json,
                    first_keyframe_ms,
                    last_keyframe_ms,
                    max_keyframe_gap_ms,
                    failure_summary,
                    updated_at_ms,
                    failed_at_ms
                ) values ($1, 'sig-arrival', 'mkv', 'ready', $2, $3, $4, $5, null, $6, null)
                on conflict(media_source_id) do update set
                    status = excluded.status,
                    seek_points_ms_json = excluded.seek_points_ms_json,
                    first_keyframe_ms = excluded.first_keyframe_ms,
                    last_keyframe_ms = excluded.last_keyframe_ms,
                    max_keyframe_gap_ms = excluded.max_keyframe_gap_ms,
                    updated_at_ms = excluded.updated_at_ms
                ",
            )
            .bind(media_source_id)
            .bind(seek_points_ms_json)
            .bind(first_keyframe_ms)
            .bind(last_keyframe_ms)
            .bind(max_keyframe_gap_ms)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })
    } else {
        anyhow::bail!("no active datastore service");
    }
}

fn mark_playback_session_failed(
    app: &App,
    playback_session_id: PlaybackSessionId,
    failure_summary: &str,
) -> Result<()> {
    let playback_session_id = playback_session_id.to_string();
    let failure_summary = failure_summary.to_string();
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(
                "
                update playback_sessions
                set state = 'failed', terminal_failure_summary = ?1
                where playback_session_id = ?2
                ",
            )
            .bind(failure_summary)
            .bind(playback_session_id)
            .execute(&pool)
            .await?;
            Ok(())
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(
                "
                update playback_sessions
                set state = 'failed', terminal_failure_summary = $1
                where playback_session_id = $2
                ",
            )
            .bind(failure_summary)
            .bind(playback_session_id)
            .execute(&pool)
            .await?;
            Ok(())
        });
    }
    anyhow::bail!("no active datastore service");
}

fn set_playback_session_last_activity(
    app: &App,
    playback_session_id: PlaybackSessionId,
    last_activity_at_ms: u64,
) -> Result<()> {
    let playback_session_id = playback_session_id.to_string();
    let last_activity_at_ms = i64::try_from(last_activity_at_ms)?;
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(
                "
                update playback_sessions
                set last_heartbeat_at_ms = ?1, updated_at_ms = ?1
                where playback_session_id = ?2
                ",
            )
            .bind(last_activity_at_ms)
            .bind(playback_session_id)
            .execute(&pool)
            .await?;
            Ok(())
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(
                "
                update playback_sessions
                set last_heartbeat_at_ms = $1, updated_at_ms = $1
                where playback_session_id = $2
                ",
            )
            .bind(last_activity_at_ms)
            .bind(playback_session_id)
            .execute(&pool)
            .await?;
            Ok(())
        });
    }
    anyhow::bail!("no active datastore service");
}

fn playback_row_counts(app: &App) -> Result<(u64, u64)> {
    let (session_count, lease_count) = if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            let session_count: i64 = sqlx::query_scalar("select count(*) from playback_sessions")
                .fetch_one(&pool)
                .await?;
            let lease_count: i64 = sqlx::query_scalar("select count(*) from stream_leases")
                .fetch_one(&pool)
                .await?;
            Ok((session_count, lease_count))
        })?
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            let session_count: i64 = sqlx::query_scalar("select count(*) from playback_sessions")
                .fetch_one(&pool)
                .await?;
            let lease_count: i64 = sqlx::query_scalar("select count(*) from stream_leases")
                .fetch_one(&pool)
                .await?;
            Ok((session_count, lease_count))
        })?
    } else {
        anyhow::bail!("no active datastore service");
    };
    Ok((u64::try_from(session_count)?, u64::try_from(lease_count)?))
}

fn playback_hls_generation_rows(
    app: &App,
    playback_session_id: PlaybackSessionId,
    stream_lease_id: StreamLeaseId,
) -> Result<(u64, u64, u64, u64)> {
    let playback_session_id = playback_session_id.to_string();
    let stream_lease_id = stream_lease_id.to_string();
    let (current_generation, requested_position_ms, media_time_origin_ms, stream_generation) =
        if let Some(sqlite) = app.datastore().sqlite_services() {
            let pool = sqlite.pool().clone();
            run_datastore_future(async move {
                let current_generation: i64 = sqlx::query_scalar(
                    "
                    select current_stream_generation
                    from playback_sessions
                    where playback_session_id = ?1
                    ",
                )
                .bind(&playback_session_id)
                .fetch_one(&pool)
                .await?;
                let (requested_position_ms, media_time_origin_ms, stream_generation): (
                    i64,
                    i64,
                    i64,
                ) = sqlx::query_as(
                    "
                    select requested_position_ms, media_time_origin_ms, stream_generation
                    from stream_leases
                    where stream_lease_id = ?1
                    ",
                )
                .bind(&stream_lease_id)
                .fetch_one(&pool)
                .await?;
                Ok((
                    current_generation,
                    requested_position_ms,
                    media_time_origin_ms,
                    stream_generation,
                ))
            })?
        } else if let Some(postgres) = app.datastore().postgres_services() {
            let pool = postgres.pool().clone();
            run_datastore_future(async move {
                let current_generation: i64 = sqlx::query_scalar(
                    "
                    select current_stream_generation
                    from playback_sessions
                    where playback_session_id = $1
                    ",
                )
                .bind(&playback_session_id)
                .fetch_one(&pool)
                .await?;
                let (requested_position_ms, media_time_origin_ms, stream_generation): (
                    i64,
                    i64,
                    i64,
                ) = sqlx::query_as(
                    "
                    select requested_position_ms, media_time_origin_ms, stream_generation
                    from stream_leases
                    where stream_lease_id = $1
                    ",
                )
                .bind(&stream_lease_id)
                .fetch_one(&pool)
                .await?;
                Ok((
                    current_generation,
                    requested_position_ms,
                    media_time_origin_ms,
                    stream_generation,
                ))
            })?
        } else {
            anyhow::bail!("no active datastore service");
        };
    Ok((
        u64::try_from(current_generation)?,
        u64::try_from(requested_position_ms)?,
        u64::try_from(media_time_origin_ms)?,
        u64::try_from(stream_generation)?,
    ))
}

fn chromium_playback_profile() -> PlaybackProfile {
    PlaybackProfile {
        browser_family: "Chromium".to_string(),
        browser_version: Some("124".to_string()),
        supported_direct_play_containers: vec!["mp4".to_string()],
        supported_video_codecs: vec![PlaybackVideoCodecSupport {
            codec: "h264".to_string(),
            profiles: vec![
                "baseline".to_string(),
                "main".to_string(),
                "high".to_string(),
            ],
            max_level: Some("5.1".to_string()),
        }],
        supported_audio_codecs: vec![
            PlaybackAudioCodecSupport {
                codec: "aac".to_string(),
                max_channels: Some(2),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "mp3".to_string(),
                max_channels: Some(2),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
        ],
        supports_native_hls: Some(false),
        supports_managed_hls: Some(true),
        supports_playback_rate: Some(true),
        supports_picture_in_picture: Some(true),
        supports_air_play: Some(false),
        supports_native_audio_tracks: Some(false),
        supports_text_subtitles: true,
        supports_image_subtitles: false,
        supports_hdr: false,
        supports_dolby_vision: false,
        supported_dolby_vision_profiles: Vec::new(),
        max_width: Some(1920),
        max_height: Some(1080),
        max_video_bit_depth: None,
        max_video_frame_rate_millifps: None,
        max_video_ref_frames: None,
        supports_interlaced_video: None,
        supports_video_rotation: None,
        supports_anamorphic_video: None,
        max_bitrate_bps: Some(10_000_000),
        bandwidth_hint_bps: None,
        supports_hls_fmp4: true,
    }
}

#[test]
fn account_age_and_pin_changes_block_existing_streams_and_decisions() -> Result<()> {
    use volt_server_core::identity::{model::CreateUserCommand, profile::{AgeGroup, PinChange}};
    use volt_model::identity::access::AssignableRole;
    let dir=tempdir()?; let database=dir.path().join("volt.sqlite3");
    let app=App::new(test_config(database.clone()))?;
    app.bootstrap_owner("owner","Owner","secret-password")?;
    let viewer=app.create_user(CreateUserCommand{username:"viewer".into(),display_name:"Viewer".into(),password:"secret-password".into(),role:AssignableRole::User})?;
    let movie_id=MovieId::new().to_string();seed_direct_play_movie(&app,&database,&movie_id)?;
    let root=app.library_roots(&app.system_actor())?[0].id;
    for permission in [volt_model::identity::access::LibraryAction::Browse,volt_model::identity::access::LibraryAction::Play] {
        app.grant_scoped_entitlement(volt_server_core::identity::model::GrantScopedEntitlementCommand {
            user_id:viewer.id,resource_kind:volt_model::identity::access::ScopedResourceKind::Library,resource_id:root.to_string(),
            entitlement:volt_server_core::identity::model::ScopedEntitlement::Library(permission),
        })?;
    }

    let signed=app.sign_in(SignInCommand{username:"viewer".into(),password:"secret-password".into(),device:DeviceRegistration{client_device_id:"age-stream".into(),name:"Test".into(),platform:"web".into()},request_is_remote:false})?;
    let actor=app.authenticate_access_token(&signed.access_token,false)?;
    let input=PlaybackDecisionInput{media_id:movie_id,media_source_id:None,playback_profile:chromium_playback_profile(),selected_audio_track_index:None,selected_subtitle_track_index:None};
    let decision=app.playback_decision(&actor,&input)?;
    let start=StartPlaybackInput{decision_id:decision.id,start_position_ms:Some(0)};
    let started=app.start_playback(&actor,&start)?;
    assert!(app.lease_file_access(&started.lease.id, false).is_ok());
    // The fixture is unrated: downgrading to Kid blocks both the old URL and a previously issued decision.
    app.set_account_profile_with_action(&app.system_action_context(),&app.system_actor(),viewer.id,AgeGroup::Kid,PinChange::Keep)?;
    assert!(app.lease_file_access(&started.lease.id, false).is_err());
    assert!(app.start_playback(&actor,&start).is_err());
    assert!(app.playback_decision(&actor,&input).is_err());
    app.set_account_profile_with_action(&app.system_action_context(),&app.system_actor(),viewer.id,AgeGroup::Adult,PinChange::Set("2468".into()))?;
    assert!(app.authenticate_access_token(&signed.access_token,false).is_err());
    assert!(app.lease_file_access(&started.lease.id, false).is_err());
    Ok(())
}

#[test]
fn update_and_stop_playback_keep_session_state_consistent_and_revoke_media_access() -> Result<()> {
    run_datastore_case(
        update_and_stop_playback_keep_session_state_consistent_and_revoke_media_access_case,
    )
}

fn update_and_stop_playback_keep_session_state_consistent_and_revoke_media_access_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: None,
        },
    )?;

    let access = app
        .lease_file_access(&started.lease.id, false)
        .map_err(|error| anyhow!("lease file access failed: {error:?}"))?;
    assert!(access.path.ends_with("arrival-2016.mp4"));

    let updated = app.report_playback_progress(
        &actor,
        &PlaybackProgressInput {
            playback_session_id: started.session.id,
            position_ms: 12_000,
            is_paused: None,
            is_muted: None,
            volume_level: None,
        },
    )?;
    assert_eq!(updated.state, PlaybackState::Active);
    assert_eq!(updated.position_ms, 12_000);
    assert!(!updated.is_paused);
    assert!(!updated.is_muted);
    assert_eq!(updated.volume_level, None);

    let paused = app.report_playback_progress(
        &actor,
        &PlaybackProgressInput {
            playback_session_id: started.session.id,
            position_ms: 14_000,
            is_paused: Some(true),
            is_muted: Some(true),
            volume_level: Some(42),
        },
    )?;
    assert_eq!(paused.state, PlaybackState::Idle);
    assert_eq!(paused.position_ms, 14_000);
    assert!(paused.is_paused);
    assert!(paused.is_muted);
    assert_eq!(paused.volume_level, Some(42));
    assert!(app.lease_file_access(&started.lease.id, false).is_ok());

    let recovered = app.active_playback_sessions(&actor, true, None)?;
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].session.id, started.session.id);
    assert!(recovered[0].session.is_paused);
    assert!(recovered[0].session.is_muted);
    assert_eq!(recovered[0].session.volume_level, Some(42));

    let pinged = app.ping_playback_session(
        &actor,
        &PingPlaybackSessionInput {
            playback_session_id: started.session.id,
        },
    )?;
    assert_eq!(pinged.state, PlaybackState::Idle);
    assert_eq!(pinged.position_ms, 14_000);
    assert!(pinged.is_paused);
    assert!(pinged.is_muted);
    assert_eq!(pinged.volume_level, Some(42));
    assert!(pinged.last_activity_at_ms.0 >= paused.last_activity_at_ms.0);

    let resumed = app.report_playback_progress(
        &actor,
        &PlaybackProgressInput {
            playback_session_id: started.session.id,
            position_ms: 16_000,
            is_paused: Some(false),
            is_muted: None,
            volume_level: None,
        },
    )?;
    assert_eq!(resumed.state, PlaybackState::Active);
    assert!(!resumed.is_paused);
    assert!(resumed.is_muted);
    assert_eq!(resumed.volume_level, Some(42));

    let stopped = app.end_playback_session(
        &actor,
        &EndPlaybackSessionInput {
            playback_session_id: started.session.id,
            position_ms: 34_000,
        },
    )?;
    assert_eq!(stopped.state, PlaybackState::Ended);
    assert_eq!(stopped.position_ms, 34_000);
    assert!(stopped.stopped_at_ms.is_some());

    assert!(app.lease_file_access(&started.lease.id, false).is_err());
    Ok(())
}

#[test]
fn active_playback_sessions_should_recover_user_sessions_and_filter_current_device() -> Result<()> {
    run_datastore_case(
        active_playback_sessions_should_recover_user_sessions_and_filter_current_device_case,
    )
}

fn active_playback_sessions_should_recover_user_sessions_and_filter_current_device_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;

    let first_sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let first_actor = app.authenticate_access_token(&first_sign_in.access_token, false)?;
    let first_decision = app.playback_decision(
        &first_actor,
        &PlaybackDecisionInput {
            media_id: movie_id.clone(),
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let first_started = app.start_playback(
        &first_actor,
        &StartPlaybackInput {
            decision_id: first_decision.id,
            start_position_ms: None,
        },
    )?;

    let second_sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "tablet-owner".to_string(),
            name: "Owner Tablet".to_string(),
            platform: "ios".to_string(),
        },
        request_is_remote: false,
    })?;
    let second_actor = app.authenticate_access_token(&second_sign_in.access_token, false)?;
    let second_decision = app.playback_decision(
        &second_actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let second_started = app.start_playback(
        &second_actor,
        &StartPlaybackInput {
            decision_id: second_decision.id,
            start_position_ms: Some(45_000),
        },
    )?;

    let all_sessions = app.active_playback_sessions(&first_actor, false, None)?;
    assert_eq!(all_sessions.len(), 2);
    let first_recovered = all_sessions
        .iter()
        .find(|session| session.session.id == first_started.session.id)
        .ok_or_else(|| anyhow!("first playback session was not recovered"))?;
    let expected_file_url = format!("/media/leases/{}/file", first_started.lease.id);
    assert_eq!(first_recovered.lease.id, first_started.lease.id);
    assert_eq!(
        first_recovered.delivery.file_url.as_deref(),
        Some(expected_file_url.as_str())
    );
    assert_eq!(
        first_recovered.audio_track_switch_policy,
        first_started.audio_track_switch_policy
    );
    assert_eq!(
        first_recovered.audio_tracks.len(),
        first_started.audio_tracks.len()
    );

    let current_device_sessions = app.active_playback_sessions(&first_actor, true, None)?;
    assert_eq!(current_device_sessions.len(), 1);
    assert_eq!(
        current_device_sessions[0].session.id,
        first_started.session.id
    );

    let old_activity_ms = TimestampMs::now().0.saturating_sub(120_000);
    set_playback_session_last_activity(&app, first_started.session.id, old_activity_ms)?;
    let recently_active_sessions =
        app.active_playback_sessions(&first_actor, false, Some(60_000))?;
    assert_eq!(recently_active_sessions.len(), 1);
    assert_eq!(
        recently_active_sessions[0].session.id,
        second_started.session.id
    );

    app.end_playback_session(
        &first_actor,
        &EndPlaybackSessionInput {
            playback_session_id: first_started.session.id,
            position_ms: 12_000,
        },
    )?;
    assert!(
        app.active_playback_sessions(&first_actor, true, None)?
            .is_empty()
    );
    let remaining_sessions = app.active_playback_sessions(&first_actor, false, None)?;
    assert_eq!(remaining_sessions.len(), 1);
    assert_eq!(remaining_sessions[0].session.id, second_started.session.id);
    Ok(())
}

#[test]
fn lease_file_access_should_reject_failed_sessions() -> Result<()> {
    run_datastore_case(lease_file_access_should_reject_failed_sessions_case)
}

fn lease_file_access_should_reject_failed_sessions_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: None,
        },
    )?;

    mark_playback_session_failed(&app, started.session.id, "worker crashed")?;

    let error = app.lease_file_access(&started.lease.id, false).unwrap_err();
    assert_eq!(
        error,
        LeaseAccessError::SessionFailed(Some("worker crashed".to_string()))
    );
    Ok(())
}

#[test]
fn playback_decision_should_choose_hls_remux_for_copy_compatible_mkv_sources() -> Result<()> {
    run_datastore_case(
        playback_decision_should_choose_hls_remux_for_copy_compatible_mkv_sources_case,
    )
}

fn playback_decision_should_choose_hls_remux_for_copy_compatible_mkv_sources_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;

    assert_eq!(decision.recommended_method, PlaybackMethod::HlsRemux);
    assert!(
        decision
            .candidate_methods
            .contains(&PlaybackMethod::HlsRemux)
    );
    assert_eq!(
        decision
            .transcode_plan_summary
            .as_ref()
            .map(|summary| summary.required),
        Some(false)
    );
    Ok(())
}

#[test]
fn playback_decision_should_return_structured_unsupported_results() -> Result<()> {
    run_datastore_case(playback_decision_should_return_structured_unsupported_results_case)
}

fn playback_decision_should_return_structured_unsupported_results_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: PlaybackProfile {
                supported_direct_play_containers: Vec::new(),
                supported_audio_codecs: Vec::new(),
                supported_video_codecs: Vec::new(),
                supports_hls_fmp4: false,
                ..chromium_playback_profile()
            },
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;

    assert_eq!(decision.recommended_method, PlaybackMethod::Unsupported);
    assert!(decision.reason_codes.iter().any(|code| {
        matches!(
            code,
            volt_model::playback::model::PlaybackReasonCode::DirectFileNotSupported
                | volt_model::playback::model::PlaybackReasonCode::HlsFmp4NotSupported
        )
    }));
    Ok(())
}

#[test]
fn start_playback_should_not_persist_hls_sessions_when_worker_preflight_fails() -> Result<()> {
    run_datastore_case(
        start_playback_should_not_persist_hls_sessions_when_worker_preflight_fails_case,
    )
}

fn start_playback_should_not_persist_hls_sessions_when_worker_preflight_fails_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    assert_eq!(decision.recommended_method, PlaybackMethod::HlsRemux);

    let error = app
        .start_playback(
            &actor,
            &StartPlaybackInput {
                decision_id: decision.id,
                start_position_ms: Some(0),
            },
        )
        .expect_err("missing tokio runtime should fail during HLS worker preflight");
    assert!(error.to_string().contains("tokio runtime"));

    let (session_count, lease_count) = playback_row_counts(&app)?;
    assert_eq!(session_count, 0);
    assert_eq!(lease_count, 0);
    Ok(())
}

#[test]
fn hls_start_uses_seek_artifact_origin_and_client_offset() -> Result<()> {
    run_datastore_case(hls_start_uses_seek_artifact_origin_and_client_offset_case)
}

#[test]
fn native_vod_keeps_a_full_timeline_and_revokes_access_at_end() -> Result<()> {
    run_datastore_case(|mut config, root, engine| {
        config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
        let app = app_for_config(config, engine)?;
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let movie_id = MovieId::new().to_string();
        seed_hls_transcode_movie(&app, &root.join("volt.sqlite3"), &movie_id)?;
        let sign_in = app.sign_in(SignInCommand {
            username: "owner".into(), password: "secret-password".into(),
            device: DeviceRegistration { client_device_id: "ios-vod".into(), name: "iPhone".into(), platform: "web".into() },
            request_is_remote: false,
        })?;
        let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
        let mut profile = chromium_playback_profile();
        profile.browser_family = "safari".into();
        profile.supports_native_hls = Some(true);
        profile.supports_managed_hls = Some(false);
        let decision = app.playback_decision(&actor, &PlaybackDecisionInput {
            media_id: movie_id, media_source_id: None, playback_profile: profile, selected_audio_track_index: None, selected_subtitle_track_index: None,
        })?;
        let runtime = tokio::runtime::Runtime::new()?;
        let _guard = runtime.enter();
        let started = app.start_playback(&actor, &StartPlaybackInput { decision_id: decision.id, start_position_ms: Some(75_000) })?;
        assert_eq!(started.session.selected_method, PlaybackMethod::HlsTranscode);
        assert_eq!(started.session.state, PlaybackState::Ready);
        assert_eq!(started.lease.media_time_origin_ms.0, 0);
        assert_eq!(started.client_start_offset_ms, 75_000);
        assert!(started.delivery.variant_manifest_url.as_deref().unwrap().ends_with("/native-vod.m3u8"));
        let access = app.lease_hls_access(&started.lease.id, false).map_err(|e| anyhow!("{e:?}"))?;
        assert!(access.native_vod);
        let manifest = fs::read_to_string(access.work_directory.join("variant.m3u8"))?;
        assert!(manifest.contains("#EXT-X-PLAYLIST-TYPE:VOD"));
        assert!(manifest.ends_with("#EXT-X-ENDLIST\n"));
        assert!(!access.work_directory.join("vod").exists(), "no sequential whole-film worker should start");
        for position_ms in [600_000, 20_000] {
            let seek = app.seek_playback_session(&actor, &SeekPlaybackInput { playback_session_id: started.session.id, position_ms })?;
            assert_eq!(seek.lease.id, started.lease.id);
            assert_eq!(seek.lease.media_time_origin_ms.0, 0);
            assert_eq!(seek.lease.requested_position_ms.0, position_ms);
            assert_eq!(seek.client_start_offset_ms, position_ms);
            assert_eq!(fs::read_to_string(access.work_directory.join("variant.m3u8"))?, manifest);
        }
        assert!(matches!(runtime.block_on(app.lease_native_vod_segment(&started.lease.id, false, "vod_999999.m4s")), Err(LeaseAccessError::Unknown)));
        app.end_playback_session(&actor, &EndPlaybackSessionInput { playback_session_id: started.session.id, position_ms: 20_000 })?;
        assert!(app.lease_hls_access(&started.lease.id, false).is_err());
        assert!(runtime.block_on(app.lease_native_vod_segment(&started.lease.id, false, "vod_00000.m4s")).is_err());
        Ok(())
    })
}

fn hls_start_uses_seek_artifact_origin_and_client_offset_case(
    mut config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_transcode_movie(&app, &database_path, &movie_id)?;
    let media_source_id = load_media_source_id_for_movie(&app, &movie_id)?;
    seed_seek_artifact(&app, media_source_id, &[0, 60_000, 120_000])?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let runtime = tokio::runtime::Runtime::new()?;
    let _guard = runtime.enter();

    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: Some(75_000),
        },
    )?;

    assert_eq!(
        started.session.selected_method,
        PlaybackMethod::HlsTranscode
    );
    assert_eq!(started.lease.media_time_origin_ms.0, 60_000);
    assert_eq!(started.lease.requested_position_ms.0, 75_000);
    assert_eq!(started.client_start_offset_ms, 15_000);
    assert_eq!(
        started
            .session
            .transcode_execution_path
            .as_ref()
            .map(|path| path.mode),
        Some(HardwareAccelerationExecutionMode::SoftwareOnly)
    );
    Ok(())
}

#[test]
fn hls_seek_rotates_generation_and_preserves_requested_position() -> Result<()> {
    run_datastore_case(hls_seek_rotates_generation_and_preserves_requested_position_case)
}

fn hls_seek_rotates_generation_and_preserves_requested_position_case(
    mut config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_transcode_movie(&app, &database_path, &movie_id)?;
    let media_source_id = load_media_source_id_for_movie(&app, &movie_id)?;
    seed_seek_artifact(&app, media_source_id, &[0, 60_000, 120_000])?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id.clone(),
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    // Keep the scheduled worker pending so both startup phases can be exercised.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let _guard = runtime.enter();
    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: Some(10_000),
        },
    )?;

    let progress = PlaybackProgressInput {
        playback_session_id: started.session.id,
        position_ms: 10_000,
        is_paused: Some(true),
        is_muted: None,
        volume_level: None,
    };
    let paused = app.report_playback_progress(&actor, &progress)?;
    assert!(paused.is_paused);
    assert_eq!(paused.state, PlaybackState::Starting);

    let seeked = app.seek_playback_session(
        &actor,
        &SeekPlaybackInput {
            playback_session_id: started.session.id,
            position_ms: 125_000,
        },
    )?;

    assert_eq!(seeked.lease.media_time_origin_ms.0, 120_000);
    assert_eq!(seeked.lease.requested_position_ms.0, 125_000);
    assert_eq!(seeked.client_start_offset_ms, 5_000);
    let resumed = app.report_playback_progress(&actor, &PlaybackProgressInput {
        position_ms: 125_000,
        is_paused: Some(false),
        ..progress
    })?;
    assert!(!resumed.is_paused);
    assert_eq!(resumed.state, PlaybackState::Seeking);

    let (current_generation, requested_position_ms, media_time_origin_ms, stream_generation) =
        playback_hls_generation_rows(&app, started.session.id, seeked.lease.id)?;
    assert_eq!(current_generation, 2);
    assert_eq!(requested_position_ms, 125_000);
    assert_eq!(media_time_origin_ms, 120_000);
    assert_eq!(stream_generation, 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_failures_should_not_leak_worker_capacity() -> Result<()> {
    run_async_datastore_case(startup_failures_should_not_leak_worker_capacity_case).await
}

async fn startup_failures_should_not_leak_worker_capacity_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(failing_runtime_ffmpeg_binary(&root)?);
    config.playback_max_concurrent_workers = 1;
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let first_decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id.clone(),
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let first = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: first_decision.id,
            start_position_ms: Some(0),
        },
    )?;

    let manifest = app.lease_hls_manifest_access(&first.lease.id, false).await;
    assert!(
        matches!(manifest, Err(LeaseAccessError::Unknown)),
        "a failed worker revokes its lease: {manifest:?}"
    );

    let second_decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let second_start = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: second_decision.id,
            start_position_ms: Some(0),
        },
    );

    assert!(
        second_start.is_ok(),
        "startup failures should free the worker slot instead of exhausting capacity: {second_start:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_that_went_away_does_not_keep_the_next_viewer_out() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let database_path = root.join("volt.sqlite3");
    let mut config = AppConfig {
        database_path: database_path.clone(),
        ..AppConfig::default()
    };
    config.media_ffmpeg_path = Some(running_runtime_ffmpeg_binary(root)?);
    config.playback_max_concurrent_workers = 1;
    let app = app_for_config(config, DatastoreEngine::Sqlite)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;
    let start = |device: &str| -> Result<_> {
        let sign_in = app.sign_in(SignInCommand {
            username: "owner".to_string(),
            password: "secret-password".to_string(),
            device: DeviceRegistration {
                client_device_id: device.to_string(),
                name: device.to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })?;
        let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
        let decision = app.playback_decision(
            &actor,
            &PlaybackDecisionInput {
                media_id: movie_id.clone(),
                media_source_id: None,
                playback_profile: chromium_playback_profile(),
                selected_audio_track_index: None,
                selected_subtitle_track_index: None,
            },
        )?;
        app.start_playback(
            &actor,
            &StartPlaybackInput {
                decision_id: decision.id,
                start_position_ms: Some(0),
            },
        )
    };

    let first = start("closed-tab")?;
    let refused = start("phone").expect_err("the only slot is in use");
    assert!(refused.to_string().contains("Try again in a minute"));

    let pool = app
        .datastore()
        .sqlite_services()
        .context("SQLite")?
        .pool()
        .clone();
    sqlx::query(
        "update playback_sessions set last_heartbeat_at_ms = last_heartbeat_at_ms - 31000
          where playback_session_id = ?1",
    )
    .bind(first.session.id.to_string())
    .execute(&pool)
    .await?;
    start("phone")?;
    Ok(())
}

#[test]
fn playback_decision_should_transcode_when_client_resolution_limit_is_exceeded() -> Result<()> {
    run_datastore_case(
        playback_decision_should_transcode_when_client_resolution_limit_is_exceeded_case,
    )
}

fn playback_decision_should_transcode_when_client_resolution_limit_is_exceeded_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let mut profile = chromium_playback_profile();
    profile.max_width = Some(1280);
    profile.max_height = Some(720);

    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: profile,
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;

    assert_eq!(decision.recommended_method, PlaybackMethod::HlsTranscode);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_start_should_fail_when_workspace_budget_is_exhausted() -> Result<()> {
    run_async_datastore_case(hls_start_should_fail_when_workspace_budget_is_exhausted_case).await
}

async fn hls_start_should_fail_when_workspace_budget_is_exhausted_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(&root)?);
    config.playback_hls_workspace_budget_bytes = 4;
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;
    std::fs::create_dir_all(app.config().playback_hls_root_dir.as_path())?;
    std::fs::write(
        app.config().playback_hls_root_dir.join("budget-fill.bin"),
        b"over-budget",
    )?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    assert_eq!(decision.recommended_method, PlaybackMethod::HlsRemux);

    let error = app
        .start_playback(
            &actor,
            &StartPlaybackInput {
                decision_id: decision.id,
                start_position_ms: None,
            },
        )
        .expect_err("workspace budget should reject HLS startup");
    assert!(error.to_string().contains("workspace budget exhausted"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_dashboard_should_reflect_live_hls_transcode_sessions() -> Result<()> {
    run_async_datastore_case(operations_dashboard_should_reflect_live_hls_transcode_sessions_case)
        .await
}

async fn operations_dashboard_should_reflect_live_hls_transcode_sessions_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(running_runtime_ffmpeg_binary(&root)?);
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_transcode_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    assert_eq!(decision.recommended_method, PlaybackMethod::HlsTranscode);

    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: Some(0),
        },
    )?;

    let manifest = app.lease_hls_manifest_access(&started.lease.id, false).await;
    assert!(manifest.is_ok(), "initial manifest request: {manifest:?}");

    let dashboard = app.operations_dashboard(&actor)?;
    assert_eq!(dashboard.streaming.active_hls_workers, 1);
    assert_eq!(dashboard.streaming.active_hls_transcode_sessions, 1);
    assert_eq!(dashboard.streaming.transcode_starts_total, 1);
    assert_eq!(dashboard.streaming.transcode_failures_total, 0);

    let stopped = app.end_playback_session(
        &actor,
        &EndPlaybackSessionInput {
            playback_session_id: started.session.id,
            position_ms: 25_000,
        },
    )?;
    assert_eq!(stopped.state, PlaybackState::Ended);

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let dashboard_after_stop = app.operations_dashboard(&actor)?;
    assert_eq!(dashboard_after_stop.streaming.active_hls_workers, 0);
    assert_eq!(
        dashboard_after_stop.streaming.active_hls_transcode_sessions,
        0
    );
    assert_eq!(dashboard_after_stop.streaming.transcode_starts_total, 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_start_should_use_a_lease_scoped_work_directory() -> Result<()> {
    run_async_datastore_case(hls_start_should_use_a_lease_scoped_work_directory_case).await
}

async fn hls_start_should_use_a_lease_scoped_work_directory_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let mut config = config;
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(&root)?);
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_hls_remux_movie(&app, &database_path, &movie_id)?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let decision = app.playback_decision(
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id,
            media_source_id: None,
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;

    let started = app.start_playback(
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: None,
        },
    )?;

    let work_directory = load_work_directory_for_lease(&app, &started.lease.id)?;
    assert!(work_directory.contains(&started.session.id.to_string()));
    assert!(work_directory.contains(&started.lease.id.to_string()));
    Ok(())
}

#[test]
fn playback_cleanup_should_remove_orphaned_hls_workdirs() -> Result<()> {
    run_datastore_case(playback_cleanup_should_remove_orphaned_hls_workdirs_case)
}

fn playback_cleanup_should_remove_orphaned_hls_workdirs_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let orphan_dir = app.config().playback_hls_root_dir.join("orphan-session");
    std::fs::create_dir_all(&orphan_dir)?;
    std::fs::write(orphan_dir.join("variant.m3u8"), "#EXTM3U\n")?;

    let report = app.cleanup_playback_runtime(&app.system_actor())?;
    assert!(report.removed_work_directories >= 1);
    assert!(!orphan_dir.exists());
    Ok(())
}

#[cfg(unix)]
fn fake_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("fake-ffmpeg.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\ncase \"$1\" in\n  -version)\n    echo \"ffmpeg version test-build\"\n    ;;\n  -encoders)\n    echo \" V..... libx264\"\n    echo \" A..... aac \"\n    echo \" S..... webvtt \"\n    ;;\n  -muxers)\n    echo \" E hls\"\n    ;;\n  -h)\n    echo \"hls muxer supports fmp4\"\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n",
    )?;
    let mut permissions = std::fs::metadata(&path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions)?;
    Ok(path)
}

#[cfg(unix)]
fn failing_runtime_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("failing-ffmpeg.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\ncase \"$1\" in\n  -version)\n    echo \"ffmpeg version test-build\"\n    ;;\n  -encoders)\n    echo \" V..... libx264\"\n    echo \" A..... aac \"\n    echo \" S..... webvtt \"\n    ;;\n  -muxers)\n    echo \" E hls\"\n    ;;\n  -h)\n    echo \"hls muxer supports fmp4\"\n    ;;\n  *)\n    exit 1\n    ;;\nesac\n",
    )?;
    let mut permissions = std::fs::metadata(&path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions)?;
    Ok(path)
}

#[cfg(unix)]
fn running_runtime_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("running-ffmpeg.sh");
    std::fs::write(
        &path,
        r#"#!/bin/sh
case "$1" in
  -version)
    echo "ffmpeg version test-build"
    exit 0
    ;;
  -encoders)
    echo " V..... libx264"
    echo " A..... aac "
    echo " S..... webvtt "
    exit 0
    ;;
  -decoders)
    exit 0
    ;;
  -filters)
    exit 0
    ;;
  -muxers)
    echo " E hls"
    exit 0
    ;;
  -h)
    echo "hls muxer supports fmp4"
    exit 0
    ;;
esac

last_arg=""
for arg in "$@"; do
  last_arg="$arg"
done

variant_path="$last_arg"
work_dir="$(dirname "$variant_path")"
mkdir -p "$work_dir"
printf '#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:1\n#EXT-X-MAP:URI="init.mp4"\n#EXTINF:1.0,\nsegment_00000.m4s\n' > "$variant_path"
printf 'init' > "$work_dir/init.mp4"
printf 'segment' > "$work_dir/segment_00000.m4s"
sleep 5
exit 0
"#,
    )?;
    let mut permissions = std::fs::metadata(&path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions)?;
    Ok(path)
}

// Use a real child process on Windows too, so worker failure/cancellation and
// process ownership are tested without depending on shell script support.
#[cfg(not(unix))]
fn windows_ffmpeg_fixture(root: &std::path::Path, mode: &str) -> Result<std::path::PathBuf> {
    let source = root.join("ffmpeg_fixture.rs");
    let binary = root.join(format!("{mode}-ffmpeg.exe"));
    fs::write(&source, include_str!("support/ffmpeg_fixture.rs"))?;
    let output = std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("--edition=2024").arg(&source).arg("-o").arg(&binary).output()?;
    anyhow::ensure!(output.status.success(), "compile FFmpeg test fixture: {}", String::from_utf8_lossy(&output.stderr));
    Ok(binary)
}

#[cfg(not(unix))]
fn fake_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    windows_ffmpeg_fixture(root, "fake")
}

#[cfg(not(unix))]
fn failing_runtime_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    windows_ffmpeg_fixture(root, "failing")
}

#[cfg(not(unix))]
fn running_runtime_ffmpeg_binary(root: &std::path::Path) -> Result<std::path::PathBuf> {
    windows_ffmpeg_fixture(root, "running")
}

#[test]
fn playback_picks_the_best_version_and_remembers_a_choice() -> Result<()> {
    run_datastore_case(playback_picks_the_best_version_and_remembers_a_choice_case)
}

fn playback_picks_the_best_version_and_remembers_a_choice_case(
    mut config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    config.media_ffmpeg_path = Some(fake_ffmpeg_binary(root)?);
    let database_path = root.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &database_path, &movie_id)?;
    let full_hd = load_media_source_id_for_movie(&app, &movie_id)?;
    let hd = add_version(&app, &movie_id, "arrival-720p.mp4", (1280, 720), "h264", 1)?;
    // The profile can't play HEVC.
    let ultra_hd = add_version(
        &app,
        &movie_id,
        "Arrival (2016) - Director's Cut.mp4",
        (3840, 1600),
        "hevc",
        1,
    )?;

    let sign_in = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&sign_in.access_token, false)?;
    let converting = chromium_playback_profile();
    let mut original_only = converting.clone();
    original_only.supports_hls_fmp4 = false;
    let decide_on = |playback_profile: &PlaybackProfile, media_source_id, audio| -> Result<MediaSourceId> {
        Ok(app
            .playback_decision(
                &actor,
                &PlaybackDecisionInput {
                    media_id: movie_id.clone(),
                    media_source_id,
                    playback_profile: playback_profile.clone(),
                    selected_audio_track_index: audio,
                    selected_subtitle_track_index: None,
                },
            )?
            .media_source
            .expect("a decision names its file")
            .media_source_id)
    };
    let decide = |media_source_id, audio| decide_on(&original_only, media_source_id, audio);
    let playable_ref = format!("movie:{movie_id}");
    let choose = |id| {
        app.set_playable_version(&app.system_action_context(), &actor, &playable_ref, id)
    };

    assert_eq!(decide(None, None)?, full_hd);
    let versions = app.playable_versions(&actor, &playable_ref, &original_only)?;
    assert_eq!(
        versions
            .iter()
            .map(|version| (version.media_source_id, version.media_features[0].as_str()))
            .collect::<Vec<_>>(),
        [(ultra_hd, "4K"), (full_hd, "1080p"), (hd, "720p")]
    );
    assert_eq!(versions[0].edition.as_deref(), Some("Director's Cut"));
    assert_eq!(versions[0].method, PlaybackMethod::Unsupported);
    assert!(versions[1].is_selected && versions.iter().all(|version| !version.is_chosen));

    // A choice stays until it is cleared, and an explicit file wins over it.
    assert!(choose(Some(hd))?);
    assert_eq!(decide(None, None)?, hd);
    assert_eq!(decide(Some(full_hd), None)?, full_hd);
    assert!(choose(None)?);
    assert_eq!(decide(None, None)?, full_hd);

    // A device that can't play the choice gets the best version it can play.
    assert!(choose(Some(ultra_hd))?);
    assert_eq!(decide(None, None)?, full_hd);
    let versions = app.playable_versions(&actor, &playable_ref, &original_only)?;
    assert!(versions[0].is_chosen && !versions[0].is_selected && versions[1].is_selected);
    assert_eq!(decide_on(&converting, None, None)?, ultra_hd);
    choose(None)?;

    // A file that plays as it is beats converting a sharper one. When every file needs
    // converting, the smallest one that fills the screen saves the server work.
    assert_eq!(decide_on(&converting, None, None)?, full_hd);
    let mut converts_everything = converting.clone();
    converts_everything.supported_video_codecs.clear();
    assert_eq!(decide_on(&converts_everything, None, None)?, full_hd);

    // Only files of this movie can be picked or asked for.
    assert!(choose(Some(MediaSourceId::new())).is_err());
    assert!(decide(Some(MediaSourceId::new()), None).is_err());

    // A track number that only one file has selects that file instead of failing.
    let other_audio = add_version(&app, &movie_id, "arrival-sd.mp4", (640, 360), "h264", 2)?;
    assert_eq!(decide(None, Some(2))?, other_audio);
    assert!(decide(None, Some(9)).is_err());
    Ok(())
}
