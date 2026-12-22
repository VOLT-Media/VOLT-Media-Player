use std::{fs, future::Future, sync::Arc};

use anyhow::{Context, Result};
use async_graphql::Request;
use tempfile::tempdir;
use volt_client_core::audit::graphql::LOAD_AUDIT_LOG_HISTORY_QUERY;
use volt_model::identity::ids::{MediaSourceId, MovieId};
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::audit::model::{AuditLogFilter, AuditLogPage};
use volt_server_core::identity::model::{DeviceRegistration, RefreshSessionCommand, SignInCommand};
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

fn test_schema_with_config(config: AppConfig) -> Result<(Arc<App>, volt_server_api::VoltSchema)> {
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    Ok((app, schema))
}

fn request_with_actor(
    app: &Arc<App>,
    query: &str,
    actor: volt_server_core::authz::model::ActorContext,
) -> Request {
    Request::new(query)
        .data(RequestActor { actor })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

fn audit_action_exists(app: &App, action: &str) -> Result<bool> {
    let (entries, _) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage {
            limit: 500,
            offset: 0,
        },
    )?;
    Ok(entries.iter().any(|entry| entry.action == action))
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
        let thread = std::thread::Builder::new().name("volt-test-api-audit-sql".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("api audit datastore thread panicked"))?;
    }

    sql_runtime().block_on(future)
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

#[tokio::test(flavor = "multi_thread")]
async fn audit_log_requires_operations_read_and_returns_entries_for_admin() -> Result<()> {
    run_datastore_case(
        "volt_api_audit_log",
        "audit log",
        |config, _database_path, expected_engine| async move {
            audit_log_requires_operations_read_and_returns_entries_for_admin_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn run_datastore_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    run(
        test_config(database_path.clone()),
        database_path,
        DatastoreEngine::Sqlite,
    )
    .await?;
    run_postgres_case(schema_prefix, skip_label, run).await
}

async fn run_postgres_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL {skip_label} smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("{schema_prefix}_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let database_path = temp.path().join("volt.sqlite3");
        let mut config = test_config(database_path.clone());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        run(config, database_path, DatastoreEngine::Postgres).await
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

async fn audit_log_requires_operations_read_and_returns_entries_for_admin_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let anonymous = schema
        .execute(Request::new(
            r#"
            query {
              auditLog {
                totalCount
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());
    let anonymous_history = schema
        .execute(Request::new(LOAD_AUDIT_LOG_HISTORY_QUERY))
        .await;
    assert!(!anonymous_history.errors.is_empty());

    let payload = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;

    let response = schema
        .execute(request_with_actor(
            &app,
            r#"
            query {
              auditLog {
                totalCount
                nodes {
                  eventSequence
                  action
                  category
                  origin
                  eventTopic
                  summaryJson
                }
              }
            }
            "#,
            actor.clone(),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert!(json["auditLog"]["totalCount"].as_u64().unwrap_or_default() >= 1);
    assert_eq!(json["auditLog"]["nodes"][0]["action"], "sign_in");
    assert!(json["auditLog"]["nodes"][0]["summaryJson"].is_object());
    let sign_in_sequence = json["auditLog"]["nodes"][0]["eventSequence"]
        .as_u64()
        .context("sign_in audit event sequence")?;

    let history_response = schema
        .execute(
            request_with_actor(&app, LOAD_AUDIT_LOG_HISTORY_QUERY, actor).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": sign_in_sequence.saturating_sub(1),
                        "limit": 10
                    }
                })),
            ),
        )
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_entries = history_json["auditLogHistory"]
        .as_array()
        .context("audit log history")?;
    let replayed_sign_in = history_entries
        .iter()
        .find(|entry| entry["eventSequence"].as_u64() == Some(sign_in_sequence))
        .context("replayed sign_in audit entry")?;
    assert_eq!(replayed_sign_in["action"], "sign_in");
    assert_eq!(replayed_sign_in["category"], "SECURITY");
    assert!(replayed_sign_in["summaryJson"].is_object());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_log_rejects_excessive_page_limits() -> Result<()> {
    run_datastore_case(
        "volt_api_audit_limit",
        "audit limit",
        |config, _database_path, expected_engine| async move {
            audit_log_rejects_excessive_page_limits_case(config, expected_engine).await
        },
    )
    .await
}

async fn audit_log_rejects_excessive_page_limits_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let payload = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;

    let response = schema
        .execute(request_with_actor(
            &app,
            r#"
            query {
              auditLog(page: { limit: 501 }) {
                totalCount
              }
            }
            "#,
            actor,
        ))
        .await;

    assert_eq!(response.errors.len(), 1);
    assert!(
        response.errors[0]
            .message
            .contains("limit must not exceed 500")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn register_device_mutation_writes_an_audit_row() -> Result<()> {
    run_datastore_case(
        "volt_api_audit_register_device",
        "audit device mutation",
        |config, _database_path, expected_engine| async move {
            register_device_mutation_writes_an_audit_row_case(config, expected_engine).await
        },
    )
    .await
}

async fn register_device_mutation_writes_an_audit_row_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let payload = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;

    let response = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              registerDevice(name: "Bedroom TV") {
                name
              }
            }
            "#,
            actor,
        ))
        .await;

    assert!(response.errors.is_empty());
    assert_eq!(
        response.data.into_json()?["registerDevice"]["name"],
        "Bedroom TV"
    );

    assert!(audit_action_exists(&app, "rename_current_device")?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn start_playback_mutation_writes_an_audit_row() -> Result<()> {
    run_datastore_case(
        "volt_api_audit_start_playback",
        "audit playback mutation",
        |config, database_path, expected_engine| async move {
            start_playback_mutation_writes_an_audit_row_case(
                config,
                &database_path,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn start_playback_mutation_writes_an_audit_row_case(
    config: AppConfig,
    database_path: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let movie_id = MovieId::new().to_string();
    seed_direct_play_movie(&app, database_path, &movie_id)?;

    let payload = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;

    let decision_request = request_with_actor(
        &app,
        r#"
        query PlaybackDecision($input: PlaybackDecisionInputType!) {
          playbackDecision(input: $input) {
            id
          }
        }
        "#,
        actor.clone(),
    )
    .variables(async_graphql::Variables::from_json(serde_json::json!({
        "input": {
            "mediaId": movie_id,
            "playbackProfile": {
                "browserFamily": "Chromium",
                "browserVersion": "124",
                "supportedDirectPlayContainers": ["mp4"],
                "supportedVideoCodecs": [{
                    "codec": "h264",
                    "profiles": ["baseline", "main", "high"],
                    "maxLevel": "5.1"
                }],
                "supportedAudioCodecs": [
                    {
                        "codec": "aac",
                        "maxChannels": 2
                    },
                    {
                        "codec": "mp3",
                        "maxChannels": 2
                    }
                ],
                "supportsTextSubtitles": true,
                "supportsImageSubtitles": false,
                "supportsHdr": false,
                "supportsDolbyVision": false,
                "maxWidth": 1920,
                "maxHeight": 1080,
                "maxBitrateBps": 10000000,
                "supportsHlsFmp4": true
            },
            "selectedAudioTrackIndex": null,
            "selectedSubtitleTrackIndex": null
        }
    })));
    let decision_response = schema.execute(decision_request).await;
    assert!(decision_response.errors.is_empty());
    let decision_json = decision_response.data.into_json()?;
    let decision_id = decision_json["playbackDecision"]["id"]
        .as_str()
        .expect("playback decision id")
        .to_string();

    let request = request_with_actor(
        &app,
        r#"
        mutation StartPlayback($input: StartPlaybackInputType!) {
          startPlayback(input: $input) {
            session {
              id
            }
          }
        }
        "#,
        actor,
    )
    .variables(async_graphql::Variables::from_json(serde_json::json!({
        "input": {
            "decisionId": decision_id
        }
    })));
    let response = schema.execute(request).await;

    assert!(response.errors.is_empty());

    assert!(audit_action_exists(&app, "start_playback")?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_filters_hide_renewals_and_name_people() -> Result<()> {
    run_datastore_case(
        "volt_api_audit_activity",
        "activity filters",
        |config, _database_path, expected_engine| async move {
            activity_filters_hide_renewals_and_name_people_case(config, expected_engine).await
        },
    )
    .await
}

async fn activity_filters_hide_renewals_and_name_people_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Olive", "secret-password")?;
    let sign_in = |username: &str, password: &str| {
        app.sign_in(SignInCommand {
            username: username.to_string(),
            password: password.to_string(),
            device: DeviceRegistration {
                client_device_id: format!("tv-{username}"),
                name: "Living room TV".to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })
    };
    let owner = sign_in("owner", "secret-password")?;
    let actor = app.authenticate_access_token(&owner.access_token, false)?;
    let run = async |query: String| -> Result<serde_json::Value> {
        let response = schema
            .execute(request_with_actor(&app, &query, actor.clone()))
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        Ok(response.data.into_json()?)
    };
    let mut ids = Vec::new();
    for (username, name) in [("sam_1", "Sam"), ("samx1", "Robin")] {
        let created = run(format!(
            r#"mutation {{ createUser(input: {{ username: "{username}", displayName: "{name}", password: "secret-password" }}) {{ id }} }}"#
        ))
        .await?;
        ids.push(created["createUser"]["id"].as_str().unwrap().to_string());
    }
    let sam = sign_in("sam_1", "secret-password")?;
    app.refresh_session(RefreshSessionCommand {
        refresh_token: sam.refresh_token,
        request_is_remote: false,
    })?;
    assert!(sign_in("SAM_1", "wrong-password").is_err());
    assert!(sign_in("samx1", "wrong-password").is_err());

    let list = async |filter: String| -> Result<Vec<serde_json::Value>> {
        let data = run(format!(
            "query {{ auditLog(filter: {{ {filter} }}, page: {{ limit: 100 }}) {{ totalCount nodes {{
                action actorName deviceName resourceName }} }} }}"
        ))
        .await?;
        let nodes = data["auditLog"]["nodes"].as_array().unwrap().clone();
        assert_eq!(data["auditLog"]["totalCount"], nodes.len());
        Ok(nodes)
    };
    let actions = |nodes: &[serde_json::Value]| {
        nodes
            .iter()
            .map(|node| node["action"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    let everything = list(String::new()).await?;
    assert!(actions(&everything).contains(&"refresh_session".to_string()));
    let shown = list("hideRoutine: true".to_string()).await?;
    assert!(!actions(&shown).contains(&"refresh_session".to_string()));

    // Every entry has exactly one kind.
    let mut by_kind = 0;
    for kind in ["SIGN_INS", "PEOPLE", "LIBRARIES", "WATCHING", "SERVER"] {
        by_kind += list(format!("kind: {kind}")).await?.len();
    }
    assert_eq!(by_kind, everything.len());

    // Sam's page holds what Sam did, what was done to Sam and Sam's failed sign-in only.
    let about_sam = list(format!(
        r#"involvesUserId: "{}", hideRoutine: true"#,
        ids[0]
    ))
    .await?;
    assert_eq!(
        actions(&about_sam),
        [
            "sign_in_failed",
            "sign_in",
            "set_user_library_access",
            "create_user"
        ]
    );
    assert_eq!(about_sam[1]["actorName"], "Sam");
    assert_eq!(about_sam[1]["deviceName"], "Living room TV");
    assert_eq!(about_sam[3]["actorName"], "Olive");
    assert_eq!(about_sam[3]["resourceName"], "Sam");

    // Removed people keep their name.
    run(format!(
        r#"mutation {{ deleteUser(userId: "{}") }}"#,
        ids[0]
    ))
    .await?;
    let removed = list("kind: PEOPLE".to_string()).await?;
    let deletion = &removed[0];
    assert_eq!(deletion["action"], "delete_user");
    assert_eq!(deletion["resourceName"], "Sam");
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
