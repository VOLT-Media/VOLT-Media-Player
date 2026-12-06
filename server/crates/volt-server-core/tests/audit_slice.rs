use std::fs;

use anyhow::{Context, Result, anyhow};
use tempfile::tempdir;
use uuid::Uuid;
use volt_model::audit::{REFRESH_FAILED_TOPIC, SIGN_IN_FAILED_TOPIC};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::AssignableRole;
use volt_model::identity::events::{
    USER_BOOTSTRAPPED_TOPIC, USER_SESSIONS_REVOKED_TOPIC, USER_UPDATED_TOPIC,
};
use volt_model::identity::ids::{MediaSourceId, MovieId};
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_model::playback::model::{
    PlaybackAudioCodecSupport, PlaybackDecisionInput, PlaybackProfile, PlaybackVideoCodecSupport,
    StartPlaybackInput,
};
use volt_server_core::audit::model::{AuditEntry, AuditLogFilter, AuditLogPage};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{
    CreateUserCommand, DeviceRegistration, RefreshSessionCommand, SignInCommand,
};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config
}

fn app_for_config(config: AppConfig, expected_engine: Option<DatastoreEngine>) -> Result<App> {
    let app = App::new(config)?;
    if let Some(expected_engine) = expected_engine {
        assert_eq!(app.datastore().engine(), expected_engine);
    }
    Ok(app)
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
        eprintln!("skipping PostgreSQL audit core smoke; VOLT_TEST_POSTGRES_URL is not set");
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
    let schema = format!("volt_core_audit_{}", uuid::Uuid::now_v7().simple());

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

fn audit_entries(app: &App) -> Result<Vec<AuditEntry>> {
    let (entries, _) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage {
            limit: 500,
            offset: 0,
        },
    )?;
    Ok(entries)
}

fn audit_entry_by_action(app: &App, action: &str) -> Result<AuditEntry> {
    audit_entries(app)?
        .into_iter()
        .find(|entry| entry.action == action)
        .ok_or_else(|| anyhow!("audit action `{action}` not found"))
}

fn durable_events(app: &App) -> Result<Vec<EventEnvelope>> {
    let event_log = app.datastore().event_log_store();
    run_datastore_future(async move { event_log.list_events().await })
}

fn event_topics(app: &App) -> Result<Vec<String>> {
    Ok(durable_events(app)?
        .into_iter()
        .map(|event| event.topic.0)
        .collect())
}

fn event_topics_for_correlation(app: &App, correlation_id: Uuid) -> Result<Vec<String>> {
    Ok(durable_events(app)?
        .into_iter()
        .filter(|event| event.correlation_id == Some(correlation_id))
        .map(|event| event.topic.0)
        .collect())
}

fn set_all_event_times(app: &App, occurred_at_ms: u64) -> Result<()> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        return run_datastore_future(async move {
            sqlx::query("update event_log set occurred_at_ms = ?")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            sqlx::query("update audit_log set occurred_at_ms = ?")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        return run_datastore_future(async move {
            sqlx::query("update event_log set occurred_at_ms = $1")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            sqlx::query("update audit_log set occurred_at_ms = $1")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    anyhow::bail!("no active datastore service");
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-test-audit-sql".to_string());
        return thread
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(future)
            })?
            .join()
            .map_err(|_| anyhow!("audit datastore thread panicked"))?;
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(future)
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
    let root_path = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("library");
    fs::create_dir_all(&root_path)?;
    let file_path = root_path.join("arrival-2016.mp4");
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
        container: Some("mp4".to_string()),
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
            codec: Some("aac".to_string()),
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
    let root_id_text = root.id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let file_path_text = file_path.display().to_string();
    let file_size_bytes = i64::try_from(fs::metadata(&file_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_text = movie_id_text.clone();
        let root_id_text = root_id_text.clone();
        let media_source_id_text = media_source_id_text.clone();
        let file_path_text = file_path_text.clone();
        let details_json = details_json.clone();
        let audio_tracks_json = audio_tracks_json.clone();
        let subtitle_tracks_json = subtitle_tracks_json.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?, ?, 'Arrival', 'First contact.', 2016, 1, ?, ?)",
            )
            .bind(&movie_id_text)
            .bind(&root_id_text)
            .bind(now_ms)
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
                    ?, ?, 'movie', ?, ?, 'arrival-2016.mp4', 'Arrival (2016).mp4', ?, ?, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, ?, 600000, 'mp4', 'h264', 'high', '4.1', 8, '4:2:0',
                    1920, 1080, 24.0, 8500000, ?, ?, ?, ?, ?, null
                )",
            )
            .bind(&media_source_id_text)
            .bind(&root_id_text)
            .bind(&movie_id_text)
            .bind(&file_path_text)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(&details_json)
            .bind(&audio_tracks_json)
            .bind(&subtitle_tracks_json)
            .bind(now_ms)
            .bind(now_ms)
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
                ) values ($1, $2, 'Arrival', 'First contact.', 2016, true, $3, $4)",
            )
            .bind(&movie_id_text)
            .bind(&root_id_text)
            .bind(now_ms)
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
                    $1, $2, 'movie', $3, $4, 'arrival-2016.mp4', 'Arrival (2016).mp4', $5, $6, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, $7, 600000, 'mp4', 'h264', 'high', '4.1', 8, '4:2:0',
                    1920, 1080, 24.0, 8500000, $8, $9, $10, $11, $12, null
                )",
            )
            .bind(&media_source_id_text)
            .bind(&root_id_text)
            .bind(&movie_id_text)
            .bind(&file_path_text)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(&details_json)
            .bind(&audio_tracks_json)
            .bind(&subtitle_tracks_json)
            .bind(now_ms)
            .bind(now_ms)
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
fn bootstrap_owner_writes_matching_event_and_audit_rows() -> Result<()> {
    let temp = tempdir()?;
    bootstrap_owner_writes_matching_event_and_audit_rows_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn bootstrap_owner_writes_matching_event_and_audit_rows_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        bootstrap_owner_writes_matching_event_and_audit_rows_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn bootstrap_owner_writes_matching_event_and_audit_rows_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;

    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let row = audit_entry_by_action(&app, "bootstrap_owner")?;

    assert_eq!(row.event_topic, USER_BOOTSTRAPPED_TOPIC);
    assert!(row.event_sequence > 0);
    assert_eq!(row.action, "bootstrap_owner");
    assert_eq!(row.category.as_str(), "identity");
    assert_eq!(row.origin.as_str(), "system");
    assert!(!event_topics_for_correlation(&app, row.correlation_id)?.is_empty());
    Ok(())
}

#[test]
fn disabling_a_user_creates_one_audit_row_and_two_correlated_events() -> Result<()> {
    let temp = tempdir()?;
    disabling_a_user_creates_one_audit_row_and_two_correlated_events_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn disabling_a_user_creates_one_audit_row_and_two_correlated_events_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        disabling_a_user_creates_one_audit_row_and_two_correlated_events_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn disabling_a_user_creates_one_audit_row_and_two_correlated_events_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system_actor = app.system_actor();
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    app.set_user_disabled(&system_actor, user.id, true)?;

    let row = audit_entry_by_action(&app, "set_user_disabled")?;
    let audit_count = audit_entries(&app)?
        .into_iter()
        .filter(|entry| entry.correlation_id == row.correlation_id)
        .count();
    let topics = event_topics_for_correlation(&app, row.correlation_id)?;

    assert_eq!(audit_count, 1);
    assert_eq!(
        topics,
        vec![
            USER_UPDATED_TOPIC.to_string(),
            USER_SESSIONS_REVOKED_TOPIC.to_string()
        ]
    );
    Ok(())
}

#[test]
fn failed_sign_in_writes_a_failed_audit_row() -> Result<()> {
    let temp = tempdir()?;
    failed_sign_in_writes_a_failed_audit_row_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn failed_sign_in_writes_a_failed_audit_row_with_postgres_when_env_url_is_available() -> Result<()>
{
    run_postgres_case(|config, root| {
        failed_sign_in_writes_a_failed_audit_row_case(config, root, Some(DatastoreEngine::Postgres))
    })
}

fn failed_sign_in_writes_a_failed_audit_row_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let error = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "wrong-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web".to_string(),
            name: "Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    });
    assert!(error.is_err());

    let row = audit_entry_by_action(&app, "sign_in_failed")?;

    assert_eq!(row.event_topic, SIGN_IN_FAILED_TOPIC);
    assert_eq!(row.outcome.as_str(), "failed");
    assert!(serde_json::to_string(&row.summary_json)?.contains("invalid_credentials"));
    Ok(())
}

#[test]
fn pruning_event_log_culls_old_events_and_cascades_audit_rows() -> Result<()> {
    let temp = tempdir()?;
    pruning_event_log_culls_old_events_and_cascades_audit_rows_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn pruning_event_log_culls_old_events_and_cascades_audit_rows_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        pruning_event_log_culls_old_events_and_cascades_audit_rows_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn pruning_event_log_culls_old_events_and_cascades_audit_rows_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    set_all_event_times(&app, 0)?;

    let report = app.prune_event_log_before_with_action(
        &app.cli_action_context(),
        &app.system_actor(),
        1,
        1,
    )?;
    assert_eq!(report.deleted_event_count, 2);

    let topics = event_topics(&app)?;
    let actions = audit_entries(&app)?
        .into_iter()
        .map(|entry| entry.action)
        .collect::<Vec<_>>();

    assert_eq!(topics, vec!["operations.event_log_pruned".to_string()]);
    assert_eq!(actions, vec!["prune_event_log".to_string()]);
    Ok(())
}

#[test]
fn pruning_event_log_requires_operations_manage() -> Result<()> {
    let temp = tempdir()?;
    pruning_event_log_requires_operations_manage_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn pruning_event_log_requires_operations_manage_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        pruning_event_log_requires_operations_manage_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn pruning_event_log_requires_operations_manage_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;

    let error = app
        .prune_event_log_before(&ActorContext::anonymous(false), u64::MAX, 1)
        .expect_err("anonymous actors must not prune the event log");

    assert!(error.to_string().contains("authentication required"));
    Ok(())
}

#[test]
fn audit_log_rejects_excessive_page_limits() -> Result<()> {
    let temp = tempdir()?;
    audit_log_rejects_excessive_page_limits_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn audit_log_rejects_excessive_page_limits_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| {
        audit_log_rejects_excessive_page_limits_case(config, root, Some(DatastoreEngine::Postgres))
    })
}

fn audit_log_rejects_excessive_page_limits_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let error = app
        .audit_log(
            &app.system_actor(),
            AuditLogFilter::default(),
            AuditLogPage {
                limit: 501,
                offset: 0,
            },
        )
        .expect_err("audit log should reject oversized page limits");

    assert!(error.to_string().contains("limit must not exceed 500"));
    Ok(())
}

#[test]
fn rename_current_device_with_action_writes_an_audit_row() -> Result<()> {
    let temp = tempdir()?;
    rename_current_device_with_action_writes_an_audit_row_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn rename_current_device_with_action_writes_an_audit_row_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        rename_current_device_with_action_writes_an_audit_row_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn rename_current_device_with_action_writes_an_audit_row_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let session = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&session.access_token, false)?;

    let renamed = app.rename_current_device_with_action(
        &app.graphql_action_context(false),
        &actor,
        "Den TV",
    )?;
    assert_eq!(renamed.name, "Den TV");

    let row = audit_entry_by_action(&app, "rename_current_device")?;

    assert_eq!(row.event_topic, "device.renamed");
    assert!(serde_json::to_string(&row.summary_json)?.contains("Den TV"));
    Ok(())
}

#[test]
fn start_playback_with_action_writes_an_audit_row() -> Result<()> {
    let temp = tempdir()?;
    start_playback_with_action_writes_an_audit_row_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn start_playback_with_action_writes_an_audit_row_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        start_playback_with_action_writes_an_audit_row_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn start_playback_with_action_writes_an_audit_row_case(
    config: AppConfig,
    root_path: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, &root_path.join("volt.sqlite3"), &movie_id)?;

    let session = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&session.access_token, false)?;

    let decision = app.playback_decision_with_action(
        &app.graphql_action_context(false),
        &actor,
        &PlaybackDecisionInput {
            media_id: movie_id.clone(),
            playback_profile: chromium_playback_profile(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
        },
    )?;
    let _ = app.start_playback_with_action(
        &app.graphql_action_context(false),
        &actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: None,
        },
    )?;

    let row = audit_entry_by_action(&app, "start_playback")?;

    assert_eq!(row.event_topic, "playback.started");
    assert!(serde_json::to_string(&row.summary_json)?.contains(&movie_id));
    Ok(())
}

#[test]
fn failed_refresh_writes_a_failed_audit_row() -> Result<()> {
    let temp = tempdir()?;
    failed_refresh_writes_a_failed_audit_row_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn failed_refresh_writes_a_failed_audit_row_with_postgres_when_env_url_is_available() -> Result<()>
{
    run_postgres_case(|config, root| {
        failed_refresh_writes_a_failed_audit_row_case(config, root, Some(DatastoreEngine::Postgres))
    })
}

fn failed_refresh_writes_a_failed_audit_row_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let session = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&session.access_token, false)?;
    assert!(app.sign_out(&actor, None)?);

    let error = app.refresh_session(RefreshSessionCommand {
        refresh_token: session.refresh_token,
        request_is_remote: false,
    });
    assert!(error.is_err());

    let row = audit_entry_by_action(&app, "refresh_failed")?;

    assert_eq!(row.event_topic, REFRESH_FAILED_TOPIC);
    assert_eq!(row.outcome.as_str(), "failed");
    assert!(serde_json::to_string(&row.summary_json)?.contains("refresh_token_revoked_or_expired"));
    Ok(())
}
