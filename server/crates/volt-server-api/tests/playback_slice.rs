#[path = "support/listen.rs"]
mod listen;
use listen::listen;

mod support;

use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{
    ACCEPT_RANGES, AUTHORIZATION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{Method, Request, StatusCode};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::playback::graphql::{
    PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY, PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION,
    PLAYBACK_DECISION_FOR_PLAYABLE_QUERY, PLAYBACK_DECISION_QUERY, PLAYBACK_EVENT_HISTORY_QUERY,
    PLAYBACK_EVENTS_SUBSCRIPTION, PLAYBACK_SESSION_EVENTS_SUBSCRIPTION,
    START_PLAYBACK_FOR_PLAYABLE_MUTATION,
};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    MediaSourceId, MovieId, PlaybackDecisionId, PlaybackSessionId, StreamLeaseId,
};
use volt_model::library::{
    MediaAudioTrack, MediaSourceTechnicalDetails, MediaSubtitleTrack, SubtitleDeliveryKind,
};
use volt_model::playback::{
    PLAYBACK_BOOKMARK_UPDATED_TOPIC, PLAYBACK_ENDED_TOPIC, PLAYBACK_PROGRESS_REPORTED_TOPIC,
    PLAYBACK_SEEKED_TOPIC, PLAYBACK_STARTED_TOPIC,
    model::{
        PlaybackDecision, PlaybackMethod, PlaybackSubtitleRenderMode, PlaybackSubtitleTrackOption,
        PlaybackSubtitleTrackStatus, PlaybackTrackSwitchPolicy,
    },
    session::{
        PlaybackBookmarkUpdated, PlaybackEnded, PlaybackProgressReported, PlaybackSeeked,
        PlaybackStarted,
    },
};
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_api::{build_router, build_schema};
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const NATIVE_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/native/volt-client-native/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/playback/graphql.rs")
);
const WASM_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/wasm/volt-client-wasm/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/playback/graphql.rs")
);

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn graphql_request(
    app: &Arc<App>,
    actor: volt_server_core::authz::model::ActorContext,
    query: &str,
) -> GraphqlRequest {
    GraphqlRequest::new(query)
        .data(RequestActor { actor })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

fn extract_client_graphql_operation<'a>(source: &'a str, operation_name: &str) -> Result<&'a str> {
    let query_marker = format!("query {operation_name} ");
    let query_marker_with_vars = format!("query {operation_name}(");
    let mutation_marker = format!("mutation {operation_name} ");
    let mutation_marker_with_vars = format!("mutation {operation_name}(");
    let operation_start = source
        .find(&query_marker)
        .or_else(|| source.find(&query_marker_with_vars))
        .or_else(|| source.find(&mutation_marker))
        .or_else(|| source.find(&mutation_marker_with_vars))
        .with_context(|| format!("find GraphQL operation {operation_name}"))?;
    let raw_start = source[..operation_start]
        .rfind("r#\"")
        .with_context(|| format!("find raw string start for {operation_name}"))?
        + 3;
    let raw_end = source[operation_start..]
        .find("\"#")
        .map(|offset| operation_start + offset)
        .with_context(|| format!("find raw string end for {operation_name}"))?;
    Ok(&source[raw_start..raw_end])
}

fn browser_playback_profile() -> serde_json::Value {
    serde_json::json!({
        "browserFamily": "Chromium",
        "browserVersion": "124",
        "supportedDirectPlayContainers": ["mkv"],
        "supportedVideoCodecs": [{
            "codec": "hevc",
            "profiles": ["main", "main10"],
            "maxLevel": "5.1"
        }],
        "supportedAudioCodecs": [{
            "codec": "aac",
            "maxChannels": 2
        }],
        "supportsTextSubtitles": true,
        "supportsImageSubtitles": false,
        "supportsHdr": true,
        "supportsDolbyVision": true,
        "supportedDolbyVisionProfiles": [{ "profile": 8, "maxLevel": 9 }],
        "maxWidth": 1920,
        "maxHeight": 1080,
        "maxBitrateBps": 10000000,
        "supportsHlsFmp4": true
    })
}

async fn execute_client_operation(
    app: &Arc<App>,
    schema: &volt_server_api::VoltSchema,
    actor: &volt_server_core::authz::model::ActorContext,
    source_label: &str,
    source: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    let operation = extract_client_graphql_operation(source, operation_name)?;
    let response = schema
        .execute(
            graphql_request(app, actor.clone(), operation)
                .variables(async_graphql::Variables::from_json(variables)),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "{source_label} client playback operation {operation_name} failed: {:?}",
            response.errors
        );
    }
    response
        .data
        .into_json()
        .with_context(|| format!("serialize {source_label} {operation_name} response"))
}

async fn assert_playback_client_operations_execute(
    app: &Arc<App>,
    schema: &volt_server_api::VoltSchema,
    actor: &volt_server_core::authz::model::ActorContext,
    source_label: &str,
    source: &str,
    movie_id: &str,
) -> Result<()> {
    let playable_ref = format!("movie:{movie_id}");
    let playable_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "LoadPlayableForWatch",
        serde_json::json!({ "playableRef": playable_ref }),
    )
    .await?;
    assert_eq!(
        playable_json["playableForWatch"]["itemId"],
        serde_json::json!(movie_id)
    );
    assert_eq!(
        playable_json["playableForWatch"]["playableRef"],
        serde_json::json!(format!("movie:{movie_id}"))
    );

    let decision_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "PlaybackDecision",
        serde_json::json!({
            "input": {
                "mediaId": movie_id,
                "playbackProfile": browser_playback_profile(),
                "selectedAudioTrackIndex": null,
                "selectedSubtitleTrackIndex": null
            }
        }),
    )
    .await?;
    let decision_id = decision_json["playbackDecision"]["id"]
        .as_str()
        .with_context(|| format!("{source_label} playback decision id"))?;

    let start_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "StartPlayback",
        serde_json::json!({
            "input": {
                "decisionId": decision_id,
                "startPositionMs": 12_000
            }
        }),
    )
    .await?;
    let playback_session_id = start_json["startPlayback"]["session"]["id"]
        .as_str()
        .with_context(|| format!("{source_label} playback session id"))?;

    execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "SeekPlaybackSession",
        serde_json::json!({
            "input": {
                "playbackSessionId": playback_session_id,
                "positionMs": 34_000
            }
        }),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "ReportPlaybackProgress",
        serde_json::json!({
            "input": {
                "playbackSessionId": playback_session_id,
                "positionMs": 45_000,
                "isPaused": false,
                "isMuted": false,
                "volumeLevel": 80
            }
        }),
    )
    .await?;
    let bookmark_set_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "SetPlaybackBookmarkPositionForPlayable",
        serde_json::json!({
            "input": {
                "playableRef": format!("movie:{movie_id}"),
                "positionMs": 65_000
            }
        }),
    )
    .await?;
    assert_eq!(
        bookmark_set_json["setPlaybackBookmarkPositionForPlayable"]["playableRef"],
        serde_json::json!(format!("movie:{movie_id}"))
    );
    assert_eq!(
        bookmark_set_json["setPlaybackBookmarkPositionForPlayable"]["positionMs"],
        serde_json::json!(65_000)
    );
    let bookmark_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "LoadPlaybackBookmark",
        serde_json::json!({ "mediaId": movie_id }),
    )
    .await?;
    assert_eq!(
        bookmark_json["playbackBookmark"]["positionMs"],
        serde_json::json!(65_000)
    );
    assert_eq!(
        bookmark_json["playbackBookmark"]["playableRef"],
        serde_json::json!(format!("movie:{movie_id}"))
    );
    let playable_bookmark_json = execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "LoadPlaybackBookmarkForPlayable",
        serde_json::json!({ "playableRef": format!("movie:{movie_id}") }),
    )
    .await?;
    assert_eq!(
        playable_bookmark_json["playbackBookmarkForPlayable"]["positionMs"],
        serde_json::json!(65_000)
    );
    assert_eq!(
        playable_bookmark_json["playbackBookmarkForPlayable"]["playableRef"],
        serde_json::json!(format!("movie:{movie_id}"))
    );
    execute_client_operation(
        app,
        schema,
        actor,
        source_label,
        source,
        "EndPlaybackSession",
        serde_json::json!({
            "input": {
                "playbackSessionId": playback_session_id,
                "positionMs": 56_000
            }
        }),
    )
    .await?;

    let topics = app.datastore().event_log_store().list_topics().await?;
    for expected_topic in [
        PLAYBACK_STARTED_TOPIC,
        PLAYBACK_SEEKED_TOPIC,
        PLAYBACK_PROGRESS_REPORTED_TOPIC,
        PLAYBACK_BOOKMARK_UPDATED_TOPIC,
        PLAYBACK_ENDED_TOPIC,
    ] {
        assert!(
            topics.iter().any(|topic| topic.as_str() == expected_topic),
            "{source_label} event log missing {expected_topic}"
        );
    }

    let events = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 500)?;
    let started_payload = events
        .iter()
        .rev()
        .filter(|event| event.topic.0.as_str() == PLAYBACK_STARTED_TOPIC)
        .filter_map(|event| serde_json::from_value::<PlaybackStarted>(event.payload.clone()).ok())
        .find(|payload| payload.playback_session_id.to_string() == playback_session_id)
        .with_context(|| format!("{source_label} playback started event log entry"))?;
    assert_eq!(started_payload.item_id, movie_id);
    assert_ne!(started_payload.method, PlaybackMethod::Unsupported);

    let seeked_payload = events
        .iter()
        .rev()
        .filter(|event| event.topic.0.as_str() == PLAYBACK_SEEKED_TOPIC)
        .filter_map(|event| serde_json::from_value::<PlaybackSeeked>(event.payload.clone()).ok())
        .find(|payload| payload.playback_session_id.to_string() == playback_session_id)
        .with_context(|| format!("{source_label} playback seeked event log entry"))?;
    assert_eq!(seeked_payload.position_ms, 34_000);

    let progress_payload = events
        .iter()
        .rev()
        .filter(|event| event.topic.0.as_str() == PLAYBACK_PROGRESS_REPORTED_TOPIC)
        .filter_map(|event| {
            serde_json::from_value::<PlaybackProgressReported>(event.payload.clone()).ok()
        })
        .find(|payload| payload.playback_session_id.to_string() == playback_session_id)
        .with_context(|| format!("{source_label} playback progress event log entry"))?;
    assert_eq!(progress_payload.position_ms, 45_000);
    assert_eq!(progress_payload.is_paused, Some(false));
    assert_eq!(progress_payload.is_muted, Some(false));
    assert_eq!(progress_payload.volume_level, Some(80));

    let bookmark_payload = events
        .iter()
        .rev()
        .filter(|event| event.topic.0.as_str() == PLAYBACK_BOOKMARK_UPDATED_TOPIC)
        .filter_map(|event| {
            serde_json::from_value::<PlaybackBookmarkUpdated>(event.payload.clone()).ok()
        })
        .find(|payload| payload.item_id == movie_id && payload.position_ms == 65_000)
        .with_context(|| format!("{source_label} playback bookmark event log entry"))?;
    assert!(bookmark_payload.resumable);

    let ended_payload = events
        .iter()
        .rev()
        .filter(|event| event.topic.0.as_str() == PLAYBACK_ENDED_TOPIC)
        .filter_map(|event| serde_json::from_value::<PlaybackEnded>(event.payload.clone()).ok())
        .find(|payload| payload.playback_session_id.to_string() == playback_session_id)
        .with_context(|| format!("{source_label} playback ended event log entry"))?;
    assert_eq!(ended_payload.position_ms, 56_000);
    Ok(())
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
        let thread = std::thread::Builder::new().name("volt-api-playback-sql".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("playback datastore thread panicked"))?;
    }

    sql_runtime().block_on(future)
}

fn seed_hls_ready_session(
    app: &App,
    database_path: &std::path::Path,
) -> Result<(StreamLeaseId, std::path::PathBuf)> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;

    let root_path = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("library");
    std::fs::create_dir_all(&root_path)?;
    let source_path = root_path.join("arrival-2016.mkv");
    std::fs::write(&source_path, b"volt-test-video")?;
    let library_root = app.add_library_root(
        &app.system_actor(),
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path.display().to_string(),
            collection_type: None,
        },
    )?;

    let movie_id = MovieId::new();
    let media_source_id = MediaSourceId::new();
    let playback_session_id = PlaybackSessionId::new();
    let stream_lease_id = StreamLeaseId::new();
    let work_dir = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("hls-work")
        .join(playback_session_id.to_string());
    std::fs::create_dir_all(&work_dir)?;
    std::fs::write(
        work_dir.join("variant.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\nsegment_00000.m4s\n",
    )?;
    std::fs::write(work_dir.join("init.mp4"), b"init")?;
    std::fs::write(work_dir.join("segment_00000.m4s"), b"segment")?;
    let artifact_dir = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("artifacts")
        .join("subtitles")
        .join(media_source_id.to_string());
    std::fs::create_dir_all(&artifact_dir)?;
    let artifact_path = artifact_dir.join("2.vtt");
    std::fs::write(
        &artifact_path,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n",
    )?;

    let now_ms = TimestampMs::now().0;
    let technical_details = MediaSourceTechnicalDetails {
        duration_ms: Some(600_000),
        container: Some("mkv".to_string()),
        video_codec: Some("hevc".to_string()),
        video_profile: Some("main10".to_string()),
        video_level: Some("153".to_string()),
        video_bit_depth: Some(10),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: Some("1:1".to_string()),
        video_display_aspect_ratio: Some("16:9".to_string()),
        video_is_anamorphic: Some(false),
        video_chroma_subsampling: Some("4:2:0".to_string()),
        video_color_range: Some("hdr".to_string()),
        video_color_range_type: Some("hdr10".to_string()),
        video_color_space: Some("bt2020nc".to_string()),
        video_color_transfer: Some("smpte2084".to_string()),
        video_color_primaries: Some("bt2020".to_string()),
        video_dovi_profile: Some(8),
        video_dovi_level: Some(6),
        video_dovi_bl_signal_compatibility_id: Some(1),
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
    let decision_json = serde_json::to_string(&PlaybackDecision {
        id: PlaybackDecisionId::new(),
        media_id: movie_id.to_string(),
        recommended_method: PlaybackMethod::HlsRemux,
        candidate_methods: vec![PlaybackMethod::HlsRemux],
        audio_track_switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
        reason_codes: Vec::new(),
        media_source: None,
        audio_tracks: Vec::new(),
        subtitle_tracks: vec![PlaybackSubtitleTrackOption {
            stream_index: 2,
            codec: Some("subrip".to_string()),
            language: Some("eng".to_string()),
            is_default: true,
            is_forced: false,
            is_sdh: false,
            title: Some("English".to_string()),
            delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            status: PlaybackSubtitleTrackStatus::Ready,
            requires_transcode: false,
            render_mode: PlaybackSubtitleRenderMode::NativeText,
            switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
            delivery_url: None,
        }],
        transcode_plan_summary: None,
    })?;

    let movie_id_text = movie_id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let playback_session_id_text = playback_session_id.to_string();
    let stream_lease_id_text = stream_lease_id.to_string();
    let library_root_id_text = library_root.id.to_string();
    let auth_session_id_text = auth.session.id.to_string();
    let user_id_text = auth.viewer.profile.id.to_string();
    let device_id_text = auth.session.device_id.to_string();
    let source_path_text = source_path.display().to_string();
    let work_dir_text = work_dir.display().to_string();
    let artifact_path_text = artifact_path.display().to_string();
    let source_size = i64::try_from(std::fs::metadata(&source_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;
    let lease_expires_at_ms = now_ms + 60_000;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_for_source = movie_id_text.clone();
        let movie_id_for_session = movie_id_text.clone();
        let library_root_id_for_source = library_root_id_text.clone();
        let library_root_id_for_session = library_root_id_text.clone();
        let media_source_id_for_session = media_source_id_text.clone();
        let media_source_id_for_lease = media_source_id_text.clone();
        let media_source_id_for_artifact = media_source_id_text.clone();
        let stream_lease_id_for_session = stream_lease_id_text.clone();
        let playback_session_id_for_lease = playback_session_id_text.clone();
        let source_path_for_artifact = source_path_text.clone();
        let work_dir_for_lease = work_dir_text.clone();
        let artifact_path_for_artifact = artifact_path_text.clone();
        let details_json = details_json.clone();
        let audio_tracks_json = audio_tracks_json.clone();
        let subtitle_tracks_json = subtitle_tracks_json.clone();
        let decision_json = decision_json.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Arrival', 'First contact.', 2016, 1, ?3, ?3)",
            )
            .bind(movie_id_text)
            .bind(library_root_id_text)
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
                    ?1, ?2, 'movie', ?3, ?4, 'arrival-2016.mkv', 'Arrival (2016).mkv', ?5, ?6, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, ?7, 600000, 'mkv', 'hevc', 'main10', '153', 10, '4:2:0',
                    1920, 1080, 24.0, 8500000, ?8, ?9, ?10, ?10, ?10, null
                )",
            )
            .bind(media_source_id_text)
            .bind(library_root_id_for_source)
            .bind(movie_id_for_source)
            .bind(source_path_text)
            .bind(source_size)
            .bind(now_ms)
            .bind(details_json)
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
            sqlx::query(
                "
                insert into playback_sessions (
                    playback_session_id, auth_session_id, user_id, device_id, library_root_id, item_kind,
                    item_id, media_source_id, mode, state, position_ms, runtime_ms,
                    selected_audio_track_index, selected_subtitle_track_index, started_at_ms, updated_at_ms,
                    last_heartbeat_at_ms, stopped_at_ms, worker_attached, active_stream_lease_id,
                    active_stream_lease_expires_at_ms, work_directory, startup_deadline_at_ms,
                    terminal_failure_summary, decision_json
                ) values (
                    ?1, ?2, ?3, ?4, ?5, 'movie', ?6, ?7, 'hls_remux', 'ready', 0, 600000,
                    null, 2, ?8, ?8, ?8, null, 1, ?9, ?10, ?11, null, null, ?12
                )
                ",
            )
            .bind(playback_session_id_text)
            .bind(auth_session_id_text)
            .bind(user_id_text)
            .bind(device_id_text)
            .bind(library_root_id_for_session)
            .bind(movie_id_for_session)
            .bind(media_source_id_for_session)
            .bind(now_ms)
            .bind(stream_lease_id_for_session)
            .bind(lease_expires_at_ms)
            .bind(work_dir_text)
            .bind(decision_json)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into stream_leases (
                    stream_lease_id, playback_session_id, media_source_id, route_scope,
                    created_at_ms, last_accessed_at_ms, expires_at_ms, revoked_at_ms, work_directory
                ) values (?1, ?2, ?3, 'hls', ?4, ?4, ?5, null, ?6)
                ",
            )
            .bind(stream_lease_id_text)
            .bind(playback_session_id_for_lease)
            .bind(media_source_id_for_lease)
            .bind(now_ms)
            .bind(lease_expires_at_ms)
            .bind(work_dir_for_lease)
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
            .bind(&library_root_id_text)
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
                    $1, $2, 'movie', $3, $4, 'arrival-2016.mkv', 'Arrival (2016).mkv', $5, $6, 'test', 'sig-arrival', 'sig-arrival',
                    'available', 'ready', null, $7, 600000, 'mkv', 'hevc', 'main10', '153', 10, '4:2:0',
                    1920, 1080, 24.0, 8500000, $8, $9, $10, $10, $10, null
                )",
            )
            .bind(&media_source_id_text)
            .bind(&library_root_id_text)
            .bind(&movie_id_text)
            .bind(&source_path_text)
            .bind(source_size)
            .bind(now_ms)
            .bind(&details_json)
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
            .bind(&source_path_text)
            .bind(&artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into playback_sessions (
                    playback_session_id, auth_session_id, user_id, device_id, library_root_id, item_kind,
                    item_id, media_source_id, mode, state, position_ms, runtime_ms,
                    selected_audio_track_index, selected_subtitle_track_index, started_at_ms, updated_at_ms,
                    last_heartbeat_at_ms, stopped_at_ms, worker_attached, active_stream_lease_id,
                    active_stream_lease_expires_at_ms, work_directory, startup_deadline_at_ms,
                    terminal_failure_summary, decision_json
                ) values (
                    $1, $2, $3, $4, $5, 'movie', $6, $7, 'hls_remux', 'ready', 0, 600000,
                    null, 2, $8, $8, $8, null, true, $9, $10, $11, null, null, $12
                )
                ",
            )
            .bind(&playback_session_id_text)
            .bind(&auth_session_id_text)
            .bind(&user_id_text)
            .bind(&device_id_text)
            .bind(&library_root_id_text)
            .bind(&movie_id_text)
            .bind(&media_source_id_text)
            .bind(now_ms)
            .bind(&stream_lease_id_text)
            .bind(lease_expires_at_ms)
            .bind(&work_dir_text)
            .bind(&decision_json)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into stream_leases (
                    stream_lease_id, playback_session_id, media_source_id, route_scope,
                    created_at_ms, last_accessed_at_ms, expires_at_ms, revoked_at_ms, work_directory
                ) values ($1, $2, $3, 'hls', $4, $4, $5, null, $6)
                ",
            )
            .bind(&stream_lease_id_text)
            .bind(&playback_session_id_text)
            .bind(&media_source_id_text)
            .bind(now_ms)
            .bind(lease_expires_at_ms)
            .bind(&work_dir_text)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok((stream_lease_id, work_dir))
}

#[tokio::test(flavor = "multi_thread")]
async fn active_playback_sessions_query_should_return_recoverable_delivery() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        active_playback_sessions_query_case(config, &root, expected_engine).await
    })
    .await
}

async fn active_playback_sessions_query_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let (lease_id, _work_dir) = seed_hls_ready_session(&app, &database_path)?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-recovery".to_string(),
            name: "Owner Recovery Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;

    let response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            r#"
            query {
              activePlaybackSessions(activeWithinMs: 60000) {
                session {
                  id
                  authSessionId
                  deviceId
                  itemKind
                  itemId
                  playableRef
                  mediaSourceId
                  selectedMethod
                  state
                  positionMs
                  isPaused
                  isMuted
                  volumeLevel
                  authSession {
                    id
                    deviceId
                    revoked
                  }
                  device {
                    id
                    name
                    platform
                  }
                  primaryArtwork {
                    itemKind
                    imageType
                    status
                    source
                    url
                  }
                }
                lease {
                  id
                  routeScope
                }
                delivery {
                  fileUrl
                  masterManifestUrl
                  variantManifestUrl
                }
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let sessions = json["activePlaybackSessions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("activePlaybackSessions should be an array"))?;
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    let playback_session_id = session["session"]["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("active playback session should include an id"))?
        .to_string();
    let auth_session_id = session["session"]["authSessionId"]
        .as_str()
        .ok_or_else(|| {
            anyhow::anyhow!("active playback session should include an auth session id")
        })?
        .to_string();
    let device_id = session["session"]["deviceId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("active playback session should include a device id"))?
        .to_string();
    let item_id = session["session"]["itemId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("active playback session should include an item id"))?
        .to_string();
    assert_eq!(session["session"]["itemKind"], "MOVIE");
    assert_eq!(
        session["session"]["playableRef"],
        format!("movie:{item_id}")
    );
    assert!(session["session"]["mediaSourceId"].as_str().is_some());
    assert_eq!(session["session"]["isPaused"], false);
    assert_eq!(session["session"]["isMuted"], false);
    assert_eq!(session["session"]["volumeLevel"], serde_json::Value::Null);
    assert_eq!(session["session"]["authSession"]["id"], auth_session_id);
    assert_eq!(session["session"]["authSession"]["deviceId"], device_id);
    assert_eq!(session["session"]["authSession"]["revoked"], false);
    assert_eq!(session["session"]["device"]["id"], device_id);
    assert_eq!(session["session"]["device"]["name"], "Owner Web");
    assert_eq!(session["session"]["device"]["platform"], "web");
    let session_artwork = &session["session"]["primaryArtwork"];
    assert_eq!(session_artwork["itemKind"], "MOVIE");
    assert_eq!(session_artwork["imageType"], "primary");
    assert_eq!(session_artwork["status"], "MISSING");
    assert!(session_artwork["source"].is_null());
    assert!(session_artwork["url"].is_null());
    assert_eq!(session["lease"]["id"], lease_id.to_string());
    assert_eq!(session["lease"]["routeScope"], "HLS");
    assert_eq!(session["delivery"]["fileUrl"], serde_json::Value::Null);
    assert_eq!(
        session["delivery"]["masterManifestUrl"],
        format!("/media/leases/{lease_id}/master.m3u8")
    );
    assert_eq!(
        session["delivery"]["variantManifestUrl"],
        format!("/media/leases/{lease_id}/variant.m3u8")
    );

    let device_playback_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                query {{
                  device(deviceId: "{device_id}") {{
                    id
                    activePlaybackSessions(activeWithinMs: 60000) {{
                      session {{
                        id
                        deviceId
                        playableRef
                      }}
                      lease {{
                        id
                      }}
                      delivery {{
                        masterManifestUrl
                      }}
                    }}
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        device_playback_response.errors.is_empty(),
        "{:?}",
        device_playback_response.errors
    );
    let device_playback_json = device_playback_response.data.into_json()?;
    let device_playback = &device_playback_json["device"]["activePlaybackSessions"][0];
    assert_eq!(
        device_playback["session"]["id"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(device_playback["session"]["deviceId"], device_id);
    assert_eq!(
        device_playback["session"]["playableRef"],
        session["session"]["playableRef"]
    );
    assert_eq!(device_playback["lease"]["id"], lease_id.to_string());
    assert_eq!(
        device_playback["delivery"]["masterManifestUrl"],
        session["delivery"]["masterManifestUrl"]
    );

    let playable_ref = session["session"]["playableRef"]
        .as_str()
        .context("active session playable ref")?;
    let scoped_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                query {{
                  activePlaybackSessionsForPlayable(
                    playableRef: "{playable_ref}"
                    activeWithinMs: 60000
                  ) {{
                    session {{
                      id
                      itemId
                      playableRef
                    }}
                    lease {{
                      id
                    }}
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        scoped_response.errors.is_empty(),
        "{:?}",
        scoped_response.errors
    );
    let scoped_json = scoped_response.data.into_json()?;
    let scoped_sessions = scoped_json["activePlaybackSessionsForPlayable"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("activePlaybackSessionsForPlayable should be an array"))?;
    assert_eq!(scoped_sessions.len(), 1);
    assert_eq!(
        scoped_sessions[0]["session"]["id"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(scoped_sessions[0]["session"]["itemId"], item_id);
    assert_eq!(scoped_sessions[0]["session"]["playableRef"], playable_ref);
    assert_eq!(scoped_sessions[0]["lease"]["id"], lease_id.to_string());

    let mut playback_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYBACK_SESSION_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "playbackSessionId": playback_session_id,
            })),
        ),
    ));
    let playback_event_next = listen(async move { playback_event_stream.next().await }).await;

    let mutation = format!(
        r#"
        mutation {{
          reportPlaybackProgress(input: {{
            playbackSessionId: "{playback_session_id}"
            positionMs: 12345
            isPaused: true
            isMuted: true
            volumeLevel: 37
          }}) {{
            id
            authSessionId
            deviceId
            playableRef
            state
            positionMs
            isPaused
            isMuted
            volumeLevel
            authSession {{
              id
              revoked
            }}
            device {{
              id
              name
            }}
          }}
        }}
        "#
    );
    let response = schema
        .execute(graphql_request(&app, actor.clone(), mutation.as_str()))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let updated = &json["reportPlaybackProgress"];
    assert_eq!(updated["id"].as_str(), Some(playback_session_id.as_str()));
    assert_eq!(updated["authSessionId"], auth_session_id);
    assert_eq!(updated["deviceId"], device_id);
    assert_eq!(updated["playableRef"], session["session"]["playableRef"]);
    assert_eq!(updated["state"], "IDLE");
    assert_eq!(updated["positionMs"], 12345);
    assert_eq!(updated["isPaused"], true);
    assert_eq!(updated["isMuted"], true);
    assert_eq!(updated["volumeLevel"], 37);
    assert_eq!(updated["authSession"]["id"], auth_session_id);
    assert_eq!(updated["authSession"]["revoked"], false);
    assert_eq!(updated["device"]["id"], device_id);
    assert_eq!(updated["device"]["name"], "Owner Web");

    let lookup = format!(
        r#"
        query {{
          playbackSession(
            playbackSessionId: "{playback_session_id}"
          ) {{
            id
            authSessionId
            deviceId
            playableRef
            state
            positionMs
            isPaused
            isMuted
            volumeLevel
            authSession {{
              id
              revoked
            }}
            device {{
              id
              name
            }}
          }}
        }}
        "#
    );
    let response = schema
        .execute(graphql_request(&app, actor.clone(), lookup.as_str()))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let session_snapshot = &json["playbackSession"];
    assert_eq!(
        session_snapshot["id"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(
        session_snapshot["playableRef"],
        session["session"]["playableRef"]
    );
    assert_eq!(session_snapshot["authSessionId"], auth_session_id);
    assert_eq!(session_snapshot["deviceId"], device_id);
    assert_eq!(session_snapshot["state"], "IDLE");
    assert_eq!(session_snapshot["positionMs"], 12345);
    assert_eq!(session_snapshot["isPaused"], true);
    assert_eq!(session_snapshot["isMuted"], true);
    assert_eq!(session_snapshot["volumeLevel"], 37);
    assert_eq!(session_snapshot["authSession"]["id"], auth_session_id);
    assert_eq!(session_snapshot["authSession"]["revoked"], false);
    assert_eq!(session_snapshot["device"]["id"], device_id);
    assert_eq!(session_snapshot["device"]["name"], "Owner Web");

    let playback_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), playback_event_next)
            .await??
            .context("playback progress subscription event")?;
    assert!(playback_event_response.errors.is_empty());
    let playback_event_json = playback_event_response.data.into_json()?;
    let playback_event = &playback_event_json["playbackSessionEvents"];
    assert!(playback_event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(playback_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    let playback_event_sequence = playback_event["sequence"].clone();
    assert_eq!(playback_event["eventKind"], "PROGRESS_REPORTED");
    assert_eq!(
        playback_event["playbackSessionId"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(playback_event["itemKind"], session["session"]["itemKind"]);
    assert_eq!(playback_event["itemId"], session["session"]["itemId"]);
    assert_eq!(
        playback_event["playableRef"],
        session["session"]["playableRef"]
    );
    assert_eq!(
        playback_event["mediaSourceId"],
        session["session"]["mediaSourceId"]
    );
    assert_eq!(
        playback_event["method"],
        session["session"]["selectedMethod"]
    );
    assert_eq!(playback_event["positionMs"], 12345);
    assert_eq!(playback_event["state"], "IDLE");
    assert_eq!(playback_event["isPaused"], true);
    assert_eq!(playback_event["isMuted"], true);
    assert_eq!(playback_event["volumeLevel"], 37);
    assert_eq!(
        playback_event["session"]["id"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(playback_event["session"]["authSessionId"], auth_session_id);
    assert_eq!(playback_event["session"]["deviceId"], device_id);
    assert_eq!(
        playback_event["session"]["authSession"]["id"],
        auth_session_id
    );
    assert_eq!(playback_event["session"]["authSession"]["revoked"], false);
    assert_eq!(playback_event["session"]["device"]["id"], device_id);
    assert_eq!(playback_event["session"]["device"]["name"], "Owner Web");
    let playback_event_artwork = &playback_event["primaryArtwork"];
    assert_eq!(playback_event_artwork["itemKind"], "MOVIE");
    assert_eq!(playback_event_artwork["itemId"], item_id);
    assert_eq!(playback_event_artwork["imageType"], "primary");
    assert_eq!(playback_event_artwork["status"], "MISSING");
    assert!(playback_event_artwork["source"].is_null());
    assert!(playback_event_artwork["url"].is_null());

    let playback_history_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYBACK_EVENT_HISTORY_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 20,
                        "filter": {
                            "playbackSessionId": playback_session_id.clone(),
                        },
                    },
                })),
            ),
        )
        .await;
    assert!(
        playback_history_response.errors.is_empty(),
        "{:?}",
        playback_history_response.errors
    );
    let playback_history_json = playback_history_response.data.into_json()?;
    let playback_history_events = playback_history_json["playbackEventHistory"]
        .as_array()
        .context("playback event history")?;
    let replayed_playback_event = playback_history_events
        .iter()
        .find(|event| event["sequence"] == playback_event_sequence)
        .context("replayed playback progress event")?;
    assert_eq!(replayed_playback_event["eventKind"], "PROGRESS_REPORTED");
    assert_eq!(
        replayed_playback_event["playbackSessionId"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(replayed_playback_event["positionMs"], 12345);
    assert_eq!(replayed_playback_event["state"], "IDLE");
    assert_eq!(
        replayed_playback_event["session"]["id"].as_str(),
        Some(playback_session_id.as_str())
    );
    assert_eq!(
        replayed_playback_event["primaryArtwork"],
        playback_event["primaryArtwork"]
    );

    let ping = format!(
        r#"
        mutation {{
          pingPlaybackSession(input: {{
            playbackSessionId: "{playback_session_id}"
          }}) {{
            id
            state
            positionMs
            isPaused
            isMuted
            volumeLevel
          }}
        }}
        "#
    );
    let response = schema
        .execute(graphql_request(&app, actor, ping.as_str()))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let pinged = &json["pingPlaybackSession"];
    assert_eq!(pinged["id"].as_str(), Some(playback_session_id.as_str()));
    assert_eq!(pinged["state"], "IDLE");
    assert_eq!(pinged["positionMs"], 12345);
    assert_eq!(pinged["isPaused"], true);
    assert_eq!(pinged["isMuted"], true);
    assert_eq!(pinged["volumeLevel"], 37);

    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;
    let playback_info_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{item_id}/PlaybackInfo?audioStreamIndex=1&subtitleStreamIndex=2"
                ))
                .header(AUTHORIZATION, format!("Bearer {}", auth.access_token))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "maxStreamingBitrate": 20_000_000,
                    "enableDirectPlay": true,
                    "enableDirectStream": true,
                    "enableTranscoding": true
                }))?))?,
        )
        .await?;
    assert_eq!(playback_info_response.status(), StatusCode::OK);
    let playback_info_body = to_bytes(playback_info_response.into_body(), 64 * 1024).await?;
    let playback_info: serde_json::Value = serde_json::from_slice(&playback_info_body)?;
    assert!(
        playback_info["PlaySessionId"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );
    assert!(
        playback_info["ErrorCode"].is_null()
            || playback_info["ErrorCode"].as_str() == Some("NotAllowed")
    );
    assert_eq!(
        playback_info["MediaSources"]
            .as_array()
            .map(std::vec::Vec::len),
        Some(1)
    );
    assert!(
        playback_info["MediaSources"][0]["Id"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );
    assert_eq!(
        playback_info["MediaSources"][0]["DefaultAudioStreamIndex"],
        1
    );
    assert_eq!(
        playback_info["MediaSources"][0]["DefaultSubtitleStreamIndex"],
        2
    );

    let playback_info_get_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{item_id}/PlaybackInfo"))
                .header(AUTHORIZATION, format!("Bearer {}", auth.access_token))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(playback_info_get_response.status(), StatusCode::OK);

    let progress_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing/Progress")
                .header(AUTHORIZATION, format!("Bearer {}", auth.access_token))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "PlaySessionId": playback_session_id,
                    "PositionTicks": 234_560_000i64,
                    "IsPaused": false,
                    "IsMuted": false,
                    "VolumeLevel": 42
                }))?))?,
        )
        .await?;
    assert_eq!(progress_response.status(), StatusCode::NO_CONTENT);

    let ping_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Sessions/Playing/Ping?playSessionId={playback_session_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {}", auth.access_token))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ping_response.status(), StatusCode::NO_CONTENT);

    let stopped_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Playing/Stopped")
                .header(AUTHORIZATION, format!("Bearer {}", auth.access_token))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "PlaySessionId": playback_session_id,
                    "PositionTicks": 345_670_000i64
                }))?))?,
        )
        .await?;
    assert_eq!(stopped_response.status(), StatusCode::NO_CONTENT);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_bookmark_mutation_updates_query_and_subscription() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        playback_bookmark_mutation_updates_query_and_subscription_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

async fn playback_bookmark_mutation_updates_query_and_subscription_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    seed_hls_ready_session(&app, &database_path)?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-bookmark-playback".to_string(),
            name: "Owner Bookmark Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;

    let active_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            r#"
            query {
              activePlaybackSessions(activeWithinMs: 60000) {
                session {
                  itemId
                }
              }
            }
            "#,
        ))
        .await;
    assert!(
        active_response.errors.is_empty(),
        "{:?}",
        active_response.errors
    );
    let active_json = active_response.data.into_json()?;
    let movie_id = active_json["activePlaybackSessions"][0]["session"]["itemId"]
        .as_str()
        .context("seeded movie id")?
        .to_string();
    let playable_ref = format!("movie:{movie_id}");

    let mut bookmark_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playableRef": playable_ref.as_str(),
                },
            })),
        ),
    ));
    let next_bookmark_event = listen(async move { bookmark_stream.next().await }).await;

    let set_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                mutation {{
                  setPlaybackBookmarkPositionForPlayable(input: {{
                    playableRef: "{playable_ref}"
                    positionMs: 65000
                  }}) {{
                    itemKind
                    itemId
                    playableRef
                    positionMs
                    runtimeMs
                    resumable
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                    }}
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(set_response.errors.is_empty(), "{:?}", set_response.errors);
    let set_json = set_response.data.into_json()?;
    let bookmark = &set_json["setPlaybackBookmarkPositionForPlayable"];
    assert_eq!(bookmark["itemKind"], "MOVIE");
    assert_eq!(bookmark["itemId"], movie_id);
    assert_eq!(bookmark["playableRef"], playable_ref);
    assert_eq!(bookmark["positionMs"], 65_000);
    assert_eq!(bookmark["runtimeMs"], 600_000);
    assert_eq!(bookmark["resumable"], true);
    let bookmark_artwork = &bookmark["primaryArtwork"];
    assert_eq!(bookmark_artwork["itemKind"], "MOVIE");
    assert_eq!(bookmark_artwork["itemId"], movie_id);
    assert_eq!(bookmark_artwork["imageType"], "primary");
    assert_eq!(bookmark_artwork["status"], "MISSING");
    assert!(bookmark_artwork["source"].is_null());
    assert!(bookmark_artwork["url"].is_null());

    let bookmark_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), next_bookmark_event)
            .await??
            .context("playback bookmark update event")?;
    assert!(
        bookmark_event_response.errors.is_empty(),
        "{:?}",
        bookmark_event_response.errors
    );
    let bookmark_event_json = bookmark_event_response.data.into_json()?;
    let bookmark_event = &bookmark_event_json["playbackBookmarkEvents"];
    assert!(bookmark_event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(bookmark_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    let bookmark_event_sequence = bookmark_event["sequence"].clone();
    assert_eq!(bookmark_event["eventKind"], "UPDATED");
    assert_eq!(bookmark_event["itemKind"], "MOVIE");
    assert_eq!(bookmark_event["itemId"], movie_id);
    assert_eq!(bookmark_event["playableRef"], playable_ref);
    assert_eq!(bookmark_event["positionMs"], 65_000);
    assert_eq!(bookmark_event["runtimeMs"], 600_000);
    assert_eq!(bookmark_event["resumable"], true);
    let bookmark_event_artwork = &bookmark_event["primaryArtwork"];
    assert_eq!(bookmark_event_artwork["itemKind"], "MOVIE");
    assert_eq!(bookmark_event_artwork["itemId"], movie_id);
    assert_eq!(bookmark_event_artwork["imageType"], "primary");
    assert_eq!(bookmark_event_artwork["status"], "MISSING");
    assert!(bookmark_event_artwork["source"].is_null());
    assert!(bookmark_event_artwork["url"].is_null());

    let bookmark_history_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 20,
                        "filter": {
                            "playableRef": playable_ref.clone(),
                        },
                    },
                })),
            ),
        )
        .await;
    assert!(
        bookmark_history_response.errors.is_empty(),
        "{:?}",
        bookmark_history_response.errors
    );
    let bookmark_history_json = bookmark_history_response.data.into_json()?;
    let bookmark_history_events = bookmark_history_json["playbackBookmarkEventHistory"]
        .as_array()
        .context("playback bookmark event history")?;
    let replayed_bookmark_event = bookmark_history_events
        .iter()
        .find(|event| event["sequence"] == bookmark_event_sequence)
        .context("replayed playback bookmark event")?;
    assert_eq!(replayed_bookmark_event["eventKind"], "UPDATED");
    assert_eq!(replayed_bookmark_event["itemId"], movie_id);
    assert_eq!(replayed_bookmark_event["playableRef"], playable_ref);
    assert_eq!(replayed_bookmark_event["positionMs"], 65_000);
    assert_eq!(replayed_bookmark_event["resumable"], true);
    assert_eq!(
        replayed_bookmark_event["primaryArtwork"],
        bookmark_event["primaryArtwork"]
    );

    let query_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                query {{
                  playbackBookmarkForPlayable(playableRef: "{playable_ref}") {{
                    playableRef
                    positionMs
                    runtimeMs
                    resumable
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                    }}
                  }}
                  playbackBookmark(mediaId: "{movie_id}") {{
                    playableRef
                    positionMs
                    runtimeMs
                    resumable
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                    }}
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        query_response.errors.is_empty(),
        "{:?}",
        query_response.errors
    );
    let query_json = query_response.data.into_json()?;
    assert_eq!(
        query_json["playbackBookmarkForPlayable"]["playableRef"],
        playable_ref
    );
    assert_eq!(
        query_json["playbackBookmark"]["playableRef"],
        query_json["playbackBookmarkForPlayable"]["playableRef"]
    );
    assert_eq!(
        query_json["playbackBookmarkForPlayable"]["positionMs"],
        query_json["playbackBookmark"]["positionMs"]
    );
    assert_eq!(
        query_json["playbackBookmarkForPlayable"]["runtimeMs"],
        600_000
    );
    assert_eq!(query_json["playbackBookmarkForPlayable"]["resumable"], true);
    assert_eq!(query_json["playbackBookmark"]["positionMs"], 65_000);
    assert_eq!(query_json["playbackBookmark"]["runtimeMs"], 600_000);
    assert_eq!(query_json["playbackBookmark"]["resumable"], true);
    let playable_query_artwork = &query_json["playbackBookmarkForPlayable"]["primaryArtwork"];
    assert_eq!(playable_query_artwork["itemKind"], "MOVIE");
    assert_eq!(playable_query_artwork["itemId"], movie_id);
    assert_eq!(playable_query_artwork["imageType"], "primary");
    assert_eq!(playable_query_artwork["status"], "MISSING");
    assert!(playable_query_artwork["source"].is_null());
    assert!(playable_query_artwork["url"].is_null());
    assert_eq!(
        query_json["playbackBookmark"]["primaryArtwork"],
        query_json["playbackBookmarkForPlayable"]["primaryArtwork"]
    );

    let mut cleared_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playableRef": playable_ref.as_str(),
                },
            })),
        ),
    ));
    let next_cleared_event = listen(async move { cleared_stream.next().await }).await;

    let clear_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                mutation {{
                  setPlaybackBookmarkPositionForPlayable(input: {{
                    playableRef: "{playable_ref}"
                    positionMs: 12000
                  }}) {{
                    positionMs
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        clear_response.errors.is_empty(),
        "{:?}",
        clear_response.errors
    );
    let clear_json = clear_response.data.into_json()?;
    assert!(clear_json["setPlaybackBookmarkPositionForPlayable"].is_null());

    let cleared_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), next_cleared_event)
            .await??
            .context("playback bookmark cleared event")?;
    assert!(
        cleared_event_response.errors.is_empty(),
        "{:?}",
        cleared_event_response.errors
    );
    let cleared_event_json = cleared_event_response.data.into_json()?;
    let cleared_event = &cleared_event_json["playbackBookmarkEvents"];
    assert_eq!(cleared_event["itemId"], movie_id);
    assert_eq!(cleared_event["positionMs"], 12_000);
    assert_eq!(cleared_event["resumable"], false);
    let cleared_event_artwork = &cleared_event["primaryArtwork"];
    assert_eq!(cleared_event_artwork["itemKind"], "MOVIE");
    assert_eq!(cleared_event_artwork["itemId"], movie_id);
    assert_eq!(cleared_event_artwork["imageType"], "primary");
    assert_eq!(cleared_event_artwork["status"], "MISSING");
    assert!(cleared_event_artwork["source"].is_null());
    assert!(cleared_event_artwork["url"].is_null());

    let cleared_query_response = schema
        .execute(graphql_request(
            &app,
            actor,
            &format!(
                r#"
                query {{
                  playbackBookmarkForPlayable(playableRef: "{playable_ref}") {{
                    positionMs
                  }}
                  playbackBookmark(mediaId: "{movie_id}") {{
                    positionMs
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        cleared_query_response.errors.is_empty(),
        "{:?}",
        cleared_query_response.errors
    );
    let cleared_query_json = cleared_query_response.data.into_json()?;
    assert!(cleared_query_json["playbackBookmarkForPlayable"].is_null());
    assert!(cleared_query_json["playbackBookmark"].is_null());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_events_subscription_receives_started_sessions() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        playback_events_subscription_receives_started_sessions_case(config, &root, expected_engine)
            .await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn end_playback_marks_completed_items_played() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        end_playback_marks_completed_items_played_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn administrators_can_stop_a_stream_and_see_it_in_the_statistics() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        administrators_can_stop_a_stream_case(config, &root, expected_engine).await
    })
    .await
}

async fn administrators_can_stop_a_stream_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    seed_hls_ready_session(&app, &root.join("volt.sqlite3"))?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-stop-stream".to_string(),
            name: "Admin Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner = app.authenticate_access_token(&auth.access_token, false)?;
    let run = async |query: String| -> Result<serde_json::Value> {
        let response = schema.execute(graphql_request(&app, owner.clone(), &query)).await;
        anyhow::ensure!(response.errors.is_empty(), "{}", response.errors[0].message);
        Ok(response.data.into_json()?)
    };
    const ACTIVE: &str = "{ activePlaybackSessions(activeWithinMs: 60000) { session { id itemId } } }";
    let active = run(ACTIVE.to_string()).await?;
    let session = &active["activePlaybackSessions"][0]["session"];
    let (id, movie) = (session["id"].as_str().context("session id")?, &session["itemId"]);
    run(format!(
        r#"mutation {{ reportPlaybackProgress(input: {{ playbackSessionId: "{id}", positionMs: 45000, isPaused: false }}) {{ id }} }}"#
    ))
    .await?;

    let stop = |message: &str| {
        format!(r#"mutation {{ stopStream(playbackSessionId: "{id}", message: "{message}") }}"#)
    };
    assert!(run(stop(&"x".repeat(201))).await.is_err());
    assert_eq!(run(stop("Bedtime")).await?["stopStream"], true);
    assert_eq!(run(ACTIVE.to_string()).await?["activePlaybackSessions"], serde_json::json!([]));
    let again = run(stop("Bedtime")).await.unwrap_err().to_string();
    assert!(again.contains("already ended"), "{again}");
    // The player's next report learns why, rather than only that the stream is gone.
    let report = run(format!(
        r#"mutation {{ reportPlaybackProgress(input: {{ playbackSessionId: "{id}", positionMs: 46000, isPaused: false }}) {{ id }} }}"#
    ))
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(report, "Stopped by the server administrator: Bedtime");

    let statistics = run("{ playStatistics(days: 7, utcOffsetMinutes: 60) }".to_string()).await?;
    let statistics = &statistics["playStatistics"];
    assert_eq!(statistics["totalPlays"], 1);
    assert_eq!(statistics["days"].as_array().context("days")?.len(), 7);
    assert_eq!(statistics["days"][6]["plays"], 1);
    assert_eq!(
        statistics["titles"][0]["key"],
        format!("movie:{}", movie.as_str().context("movie id")?)
    );
    assert_eq!(statistics["users"][0]["label"], "Owner");
    assert_eq!(statistics["platforms"][0]["key"], "web");
    assert!(run("{ playStatistics(days: 0) }".to_string()).await.is_err());
    Ok(())
}

async fn end_playback_marks_completed_items_played_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    seed_hls_ready_session(&app, &database_path)?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-complete-playback".to_string(),
            name: "Owner Completion Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;

    let active_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            r#"
            query {
              activePlaybackSessions(activeWithinMs: 60000) {
                session {
                  id
                  itemId
                }
              }
            }
            "#,
        ))
        .await;
    assert!(
        active_response.errors.is_empty(),
        "{:?}",
        active_response.errors
    );
    let active_json = active_response.data.into_json()?;
    let playback_session_id = active_json["activePlaybackSessions"][0]["session"]["id"]
        .as_str()
        .context("seeded playback session id")?
        .to_string();
    let movie_id = active_json["activePlaybackSessions"][0]["session"]["itemId"]
        .as_str()
        .context("seeded movie id")?
        .to_string();
    let item_ref = format!("movie:{movie_id}");

    let mut user_item_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        &format!(
            r#"
            subscription {{
              userItemDataEvents(itemRef: "{item_ref}") {{
                sequence
                occurredAtMs
                itemData {{
                  itemRef
                  played
                  playCount
                  lastPlayedAtMs
                }}
              }}
            }}
            "#
        ),
    )));
    let next_user_item_event = listen(async move { user_item_stream.next().await }).await;

    let end_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            &format!(
                r#"
                mutation {{
                  endPlaybackSession(input: {{
                    playbackSessionId: "{playback_session_id}"
                    positionMs: 570000
                  }}) {{
                    id
                    state
                    positionMs
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(end_response.errors.is_empty(), "{:?}", end_response.errors);
    let end_json = end_response.data.into_json()?;
    assert_eq!(end_json["endPlaybackSession"]["state"], "ENDED");
    assert_eq!(end_json["endPlaybackSession"]["positionMs"], 570000);

    let user_item_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), next_user_item_event)
            .await??
            .context("completed playback user item data event")?;
    assert!(
        user_item_event_response.errors.is_empty(),
        "{:?}",
        user_item_event_response.errors
    );
    let user_item_event_json = user_item_event_response.data.into_json()?;
    assert!(
        user_item_event_json["userItemDataEvents"]["sequence"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let user_item_event = &user_item_event_json["userItemDataEvents"]["itemData"];
    assert_eq!(user_item_event["itemRef"], item_ref);
    assert_eq!(user_item_event["played"], true);
    assert_eq!(user_item_event["playCount"], 1);
    assert!(
        user_item_event["lastPlayedAtMs"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );

    let data_response = schema
        .execute(graphql_request(
            &app,
            actor,
            &format!(
                r#"
                query {{
                  userItemData(itemRef: "{item_ref}") {{
                    played
                    playCount
                    lastPlayedAtMs
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(
        data_response.errors.is_empty(),
        "{:?}",
        data_response.errors
    );
    let data_json = data_response.data.into_json()?;
    assert_eq!(data_json["userItemData"]["played"], true);
    assert_eq!(data_json["userItemData"]["playCount"], 1);
    assert!(
        data_json["userItemData"]["lastPlayedAtMs"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    Ok(())
}

async fn playback_events_subscription_receives_started_sessions_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = root.join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    seed_hls_ready_session(&app, &database_path)?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-start-events".to_string(),
            name: "Owner Playback Events Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;

    let active_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            r#"
            query {
              activePlaybackSessions(activeWithinMs: 60000) {
                session {
                  itemId
                }
              }
            }
            "#,
        ))
        .await;
    assert!(
        active_response.errors.is_empty(),
        "{:?}",
        active_response.errors
    );
    let active_json = active_response.data.into_json()?;
    let movie_id = active_json["activePlaybackSessions"][0]["session"]["itemId"]
        .as_str()
        .context("seeded movie id")?
        .to_string();
    let playable_ref = format!("movie:{movie_id}");

    let mut stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYBACK_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playableRef": playable_ref.as_str(),
                },
            })),
        ),
    ));
    let next_event = listen(async move { stream.next().await }).await;

    let playback_profile = serde_json::json!({
        "browserFamily": "Chromium",
        "browserVersion": "124",
        "supportedDirectPlayContainers": ["mkv"],
        "supportedVideoCodecs": [{
            "codec": "hevc",
            "profiles": ["main", "main10"],
            "maxLevel": "5.1"
        }],
        "supportedAudioCodecs": [{
            "codec": "aac",
            "maxChannels": 2
        }],
        "supportsTextSubtitles": true,
        "supportsImageSubtitles": false,
        "supportsHdr": true,
        "supportsDolbyVision": true,
        "supportedDolbyVisionProfiles": [{ "profile": 8, "maxLevel": 9 }],
        "maxWidth": 1920,
        "maxHeight": 1080,
        "maxBitrateBps": 10000000,
        "supportsHlsFmp4": true
    });

    let direct_decision_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYBACK_DECISION_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "mediaId": movie_id.clone(),
                        "playbackProfile": playback_profile.clone(),
                        "selectedAudioTrackIndex": null,
                        "selectedSubtitleTrackIndex": null
                    }
                })),
            ),
        )
        .await;
    assert!(
        direct_decision_response.errors.is_empty(),
        "{:?}",
        direct_decision_response.errors
    );
    let direct_decision_json = direct_decision_response.data.into_json()?;

    let playable_decision_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYBACK_DECISION_FOR_PLAYABLE_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playableRef": playable_ref.clone(),
                        "playbackProfile": playback_profile.clone(),
                        "selectedAudioTrackIndex": null,
                        "selectedSubtitleTrackIndex": null
                    }
                })),
            ),
        )
        .await;
    assert!(
        playable_decision_response.errors.is_empty(),
        "{:?}",
        playable_decision_response.errors
    );
    let playable_decision_json = playable_decision_response.data.into_json()?;
    assert_eq!(
        direct_decision_json["playbackDecision"]["mediaId"].as_str(),
        Some(movie_id.as_str())
    );
    assert!(direct_decision_json["playbackDecision"]["playableRef"].is_null());
    assert!(direct_decision_json["playbackDecision"]["primaryArtwork"].is_null());
    assert_eq!(
        playable_decision_json["playbackDecisionForPlayable"]["mediaId"].as_str(),
        Some(movie_id.as_str())
    );
    assert_eq!(
        playable_decision_json["playbackDecisionForPlayable"]["playableRef"].as_str(),
        Some(playable_ref.as_str())
    );
    assert_eq!(
        playable_decision_json["playbackDecisionForPlayable"]["recommendedMethod"],
        direct_decision_json["playbackDecision"]["recommendedMethod"]
    );
    let decision_artwork = &playable_decision_json["playbackDecisionForPlayable"]["primaryArtwork"];
    assert_eq!(decision_artwork["itemKind"], "MOVIE");
    assert_eq!(decision_artwork["itemId"], movie_id);
    assert_eq!(decision_artwork["imageType"], "primary");
    assert_eq!(decision_artwork["status"], "MISSING");
    assert!(decision_artwork["source"].is_null());
    assert!(decision_artwork["url"].is_null());

    let start_response = schema
        .execute(
            graphql_request(&app, actor.clone(), START_PLAYBACK_FOR_PLAYABLE_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playableRef": playable_ref.clone(),
                        "playbackProfile": playback_profile.clone(),
                        "selectedAudioTrackIndex": null,
                        "selectedSubtitleTrackIndex": null,
                        "startPositionMs": 9000
                    }
                })),
            ),
        )
        .await;
    assert!(
        start_response.errors.is_empty(),
        "{:?}",
        start_response.errors
    );
    let start_json = start_response.data.into_json()?;
    let playback_session_id = start_json["startPlaybackForPlayable"]["session"]["id"]
        .as_str()
        .context("started playback session id")?;
    let started_item_id = start_json["startPlaybackForPlayable"]["session"]["itemId"]
        .as_str()
        .context("started playback item id")?;
    let selected_method = start_json["startPlaybackForPlayable"]["session"]["selectedMethod"]
        .as_str()
        .context("started playback method")?;
    let start_artwork = &start_json["startPlaybackForPlayable"]["session"]["primaryArtwork"];
    assert_eq!(start_artwork["itemKind"], "MOVIE");
    assert_eq!(start_artwork["imageType"], "primary");
    assert_eq!(start_artwork["status"], "MISSING");
    assert!(start_artwork["source"].is_null());
    assert!(start_artwork["url"].is_null());

    let event_response = tokio::time::timeout(std::time::Duration::from_secs(2), next_event)
        .await??
        .context("playback started event")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["playbackEvents"];
    assert!(event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(event["eventKind"], "STARTED");
    assert_eq!(
        event["playbackSessionId"].as_str(),
        Some(playback_session_id)
    );
    assert_eq!(event["itemKind"], "MOVIE");
    assert_eq!(event["itemId"].as_str(), Some(started_item_id));
    assert_eq!(event["playableRef"], playable_ref);
    assert!(event["mediaSourceId"].as_str().is_some());
    assert_eq!(event["method"].as_str(), Some(selected_method));
    assert!(event["positionMs"].is_null());
    assert_playback_client_operations_execute(
        &app,
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        &movie_id,
    )
    .await?;
    assert_playback_client_operations_execute(
        &app,
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        &movie_id,
    )
    .await?;
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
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
        eprintln!("skipping PostgreSQL playback API smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_playback_{}", uuid::Uuid::now_v7().simple());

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
async fn bitrate_test_route_should_return_default_probe_bytes_for_authenticated_user() -> Result<()>
{
    run_datastore_case(|config, _root, expected_engine| async move {
        bitrate_test_route_should_return_default_probe_bytes_case(config, expected_engine).await
    })
    .await
}

async fn bitrate_test_route_should_return_default_probe_bytes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "bitrate-default")?;
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;

    let response = router
        .oneshot(
            Request::builder()
                .uri("/Playback/BitrateTest")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/octet-stream")
    );
    assert_eq!(
        response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some("102400")
    );
    let body = to_bytes(response.into_body(), 102_401).await?;
    assert_eq!(body.len(), 102_400);
    assert!(body.iter().any(|byte| *byte != 0));

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrate_test_route_should_honor_requested_probe_size() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        bitrate_test_route_should_honor_requested_probe_size_case(config, expected_engine).await
    })
    .await
}

async fn bitrate_test_route_should_honor_requested_probe_size_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "bitrate-custom")?;
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;

    let response = router
        .oneshot(
            Request::builder()
                .uri("/Playback/BitrateTest?size=64")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some("64")
    );
    let body = to_bytes(response.into_body(), 65).await?;
    assert_eq!(body.len(), 64);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrate_test_route_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        bitrate_test_route_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn bitrate_test_route_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;

    let response = router
        .oneshot(
            Request::builder()
                .uri("/Playback/BitrateTest?size=64")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrate_test_route_should_accept_jellyfin_token_forms() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        bitrate_test_route_should_accept_jellyfin_token_forms_case(config, expected_engine).await
    })
    .await
}

async fn bitrate_test_route_should_accept_jellyfin_token_forms_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "bitrate-jellyfin-token-headers")?;
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;
    let media_browser_authorization = format!(
        r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="bitrate-legacy", Version="10.10.0", Token="{token}""#
    );

    for (header_name, header_value) in [
        (AUTHORIZATION.as_str(), media_browser_authorization.as_str()),
        ("X-Emby-Token", token.as_str()),
        ("X-MediaBrowser-Token", token.as_str()),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/Playback/BitrateTest?size=16")
                    .header(header_name, header_value)
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::OK, "{header_name}");
        let body = to_bytes(response.into_body(), 17).await?;
        assert_eq!(body.len(), 16, "{header_name}");
    }

    for uri in [
        format!("/Playback/BitrateTest?size=16&ApiKey={token}"),
        format!("/Playback/BitrateTest?size=16&api_key={token}"),
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty())?)
            .await?;

        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let body = to_bytes(response.into_body(), 17).await?;
        assert_eq!(body.len(), 16, "{uri}");
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrate_test_route_should_reject_out_of_bounds_sizes() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        bitrate_test_route_should_reject_out_of_bounds_sizes_case(config, expected_engine).await
    })
    .await
}

async fn bitrate_test_route_should_reject_out_of_bounds_sizes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "bitrate-bounds")?;
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;

    for uri in [
        "/Playback/BitrateTest?size=0",
        "/Playback/BitrateTest?size=100000001",
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_routes_should_serve_master_manifest_variant_and_segments() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        hls_routes_should_serve_master_manifest_variant_and_segments_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

async fn hls_routes_should_serve_master_manifest_variant_and_segments_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (lease_id, work_dir) = seed_hls_ready_session(&app, &root.join("volt.sqlite3"))?;
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4600,
        )))),
    )?;

    let master = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/media/leases/{lease_id}/master.m3u8"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(master.status(), StatusCode::OK);
    let master_body = to_bytes(master.into_body(), usize::MAX).await?;
    let master_text = String::from_utf8(master_body.to_vec())?;
    assert!(master_text.contains("#EXTM3U"));
    assert!(master_text.contains("variant.m3u8"));
    assert!(master_text.contains("BANDWIDTH=8500000"));
    assert!(master_text.contains("AVERAGE-BANDWIDTH=8500000"));
    assert!(master_text.contains("CODECS=\"hvc1.2.4.L153.B0,mp4a.40.2\""));
    assert!(master_text.contains("RESOLUTION=1920x1080"));
    assert!(master_text.contains("FRAME-RATE=24.000"));
    assert!(master_text.contains("VIDEO-RANGE=PQ"));
    assert!(master_text.contains("SUPPLEMENTAL-CODECS=\"dvh1.08.06/db1p\""));
    assert!(master_text.contains(
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",DEFAULT=YES,FORCED=NO,AUTOSELECT=YES,URI=\"subtitles/2/subtitles.m3u8?SegmentLength=30\",LANGUAGE=\"eng\""
    ));
    assert!(master_text.contains("SUBTITLES=\"subs\""));
    assert!(!master_text.contains("CLOSED-CAPTIONS"));

    let without_subtitles = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/media/leases/{lease_id}/master.m3u8?subtitles=off"))
                .body(Body::empty())?,
        )
        .await?;
    let without_subtitles = to_bytes(without_subtitles.into_body(), usize::MAX).await?;
    let without_subtitles = String::from_utf8(without_subtitles.to_vec())?;
    assert!(!without_subtitles.contains("SUBTITLES"));
    assert!(without_subtitles.contains("CLOSED-CAPTIONS=NONE"));

    let master_head = router
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!("/media/leases/{lease_id}/master.m3u8"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(master_head.status(), StatusCode::OK);
    assert_eq!(
        master_head
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        master_head
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok()),
        Some(master_text.len())
    );
    let master_head_body = to_bytes(master_head.into_body(), usize::MAX).await?;
    assert!(master_head_body.is_empty());

    let subtitle_playlist = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/subtitles/2/subtitles.m3u8"
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(subtitle_playlist.status(), StatusCode::OK);
    let subtitle_playlist_body = to_bytes(subtitle_playlist.into_body(), usize::MAX).await?;
    let subtitle_playlist_text = String::from_utf8(subtitle_playlist_body.to_vec())?;
    assert!(subtitle_playlist_text.contains("#EXT-X-TARGETDURATION:30"));
    assert!(subtitle_playlist_text.contains("#EXT-X-PLAYLIST-TYPE:VOD"));
    assert!(subtitle_playlist_text.contains("#EXTINF:30.000,"));
    assert!(subtitle_playlist_text.contains(
        "stream.vtt?CopyTimestamps=true&AddVttTimeMap=true&StartPositionTicks=0&EndPositionTicks=300000000"
    ));
    assert!(subtitle_playlist_text.contains(
        "stream.vtt?CopyTimestamps=true&AddVttTimeMap=true&StartPositionTicks=5700000000&EndPositionTicks=6000000000"
    ));
    assert!(subtitle_playlist_text.contains("#EXT-X-ENDLIST"));

    let subtitle = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/subtitles/2/stream.vtt?CopyTimestamps=true&AddVttTimeMap=true&StartPositionTicks=0&EndPositionTicks=300000000"
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(subtitle.status(), StatusCode::OK);
    let subtitle_body = to_bytes(subtitle.into_body(), usize::MAX).await?;
    let subtitle_text = String::from_utf8(subtitle_body.to_vec())?;
    assert!(subtitle_text.contains("WEBVTT"));
    assert!(subtitle_text.contains("X-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000"));
    assert!(subtitle_text.contains("Hello"));

    // A player asks for its subtitle file once, usually before the first segment exists.
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        sqlx::query("update playback_sessions set state = 'starting'")
            .execute(&pool)
            .await?;
        let early = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/media/leases/{lease_id}/subtitles/2"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(early.status(), StatusCode::OK);
        sqlx::query("update playback_sessions set state = 'ready'")
            .execute(&pool)
            .await?;
    }

    let variant = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/media/leases/{lease_id}/variant.m3u8"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(variant.status(), StatusCode::OK);
    let variant_body = to_bytes(variant.into_body(), usize::MAX).await?;
    let variant_text = String::from_utf8(variant_body.to_vec())?;
    assert!(variant_text.contains("segments/init.mp4"));
    assert!(variant_text.contains("segments/segment_00000.m4s"));

    let variant_head = router
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!("/media/leases/{lease_id}/variant.m3u8"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(variant_head.status(), StatusCode::OK);
    assert_eq!(
        variant_head
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        variant_head
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok()),
        Some(variant_text.len())
    );
    let variant_head_body = to_bytes(variant_head.into_body(), usize::MAX).await?;
    assert!(variant_head_body.is_empty());

    let init_segment = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/media/leases/{lease_id}/segments/init.mp4"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(init_segment.status(), StatusCode::OK);
    let init_body = to_bytes(init_segment.into_body(), usize::MAX).await?;
    assert_eq!(init_body.as_ref(), b"init");

    let segment = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/segments/segment_00000.m4s"
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(segment.status(), StatusCode::OK);
    let segment_body = to_bytes(segment.into_body(), usize::MAX).await?;
    assert_eq!(segment_body.as_ref(), b"segment");

    let partial_segment = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/segments/segment_00000.m4s"
                ))
                .header(RANGE, "bytes=1-3")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(partial_segment.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        partial_segment
            .headers()
            .get(ACCEPT_RANGES)
            .and_then(|value| value.to_str().ok()),
        Some("bytes")
    );
    assert_eq!(
        partial_segment
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok()),
        Some("bytes 1-3/7")
    );
    assert_eq!(
        partial_segment
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some("3")
    );
    let partial_segment_body = to_bytes(partial_segment.into_body(), usize::MAX).await?;
    assert_eq!(partial_segment_body.as_ref(), b"egm");

    let partial_segment_head = router
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!(
                    "/media/leases/{lease_id}/segments/segment_00000.m4s"
                ))
                .header(RANGE, "bytes=1-3")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(partial_segment_head.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        partial_segment_head
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok()),
        Some("bytes 1-3/7")
    );
    assert_eq!(
        partial_segment_head
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some("3")
    );
    let partial_segment_head_body = to_bytes(partial_segment_head.into_body(), usize::MAX).await?;
    assert!(partial_segment_head_body.is_empty());

    let growing_segment_path = work_dir.join("segment_00002.m4s");
    tokio::fs::write(&growing_segment_path, b"partial").await?;
    let next_segment_path = work_dir.join("segment_00003.m4s");
    let growing_writer = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        tokio::fs::write(&growing_segment_path, b"complete-segment").await?;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        tokio::fs::write(next_segment_path, b"next-segment").await
    });
    let growing_segment = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/segments/segment_00002.m4s"
                ))
                .body(Body::empty())?,
        )
        .await?;
    growing_writer.await??;
    assert_eq!(growing_segment.status(), StatusCode::OK);
    let growing_segment_body = to_bytes(growing_segment.into_body(), usize::MAX).await?;
    assert_eq!(growing_segment_body.as_ref(), b"complete-segment");

    let delayed_segment_path = work_dir.join("segment_00001.m4s");
    let delayed_writer = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        tokio::fs::write(delayed_segment_path, b"delayed-segment").await
    });
    let delayed_segment = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/media/leases/{lease_id}/segments/segment_00001.m4s"
                ))
                .body(Body::empty())?,
        )
        .await?;
    delayed_writer.await??;
    assert_eq!(delayed_segment.status(), StatusCode::OK);
    let delayed_segment_body = to_bytes(delayed_segment.into_body(), usize::MAX).await?;
    assert_eq!(delayed_segment_body.as_ref(), b"delayed-segment");
    Ok(())
}
