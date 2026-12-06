#![recursion_limit = "256"]

use volt_client_core::artwork::projection::LibraryItemKindSnapshot;
use volt_client_core::playback::projection::{
    HardwareAccelerationExecutionModeSnapshot, HardwareAccelerationStackKindSnapshot,
    PlaybackBookmarkEventHistoryBatch, PlaybackBookmarkEventKindSnapshot,
    PlaybackBookmarkEventSnapshot, PlaybackBookmarkProjectionState, PlaybackBookmarkSnapshot,
    PlaybackDeviceSnapshot, PlaybackEventHistoryBatch, PlaybackItemKindSnapshot,
    PlaybackMethodSnapshot, PlaybackSessionEventKindSnapshot, PlaybackSessionEventSnapshot,
    PlaybackSessionProjectionState, PlaybackSessionSnapshot, PlaybackStateSnapshot,
    PrimaryArtworkSnapshot, PrimaryArtworkSourceSnapshot, PrimaryArtworkStatusSnapshot,
    TranscodeExecutionPathSnapshot,
};

fn artwork(item_id: &str) -> PrimaryArtworkSnapshot {
    PrimaryArtworkSnapshot {
        item_kind: LibraryItemKindSnapshot::Movie,
        item_id: item_id.to_string(),
        library_root_id: "root-1".to_string(),
        image_type: "Primary".to_string(),
        status: PrimaryArtworkStatusSnapshot::Available,
        source: Some(PrimaryArtworkSourceSnapshot::Remote),
        url: Some(format!("/artwork/{item_id}/primary")),
        content_type: Some("image/jpeg".to_string()),
        content_length_bytes: Some(2048),
    }
}

fn session(id: &str, position_ms: u64, state: PlaybackStateSnapshot) -> PlaybackSessionSnapshot {
    PlaybackSessionSnapshot {
        id: id.to_string(),
        auth_session_id: "auth-session-1".to_string(),
        user_id: "user-1".to_string(),
        device_id: "device-1".to_string(),
        auth_session: None,
        device: Some(PlaybackDeviceSnapshot {
            id: "device-1".to_string(),
            name: "Living Room".to_string(),
        }),
        item_kind: PlaybackItemKindSnapshot::Movie,
        item_id: "movie-1".to_string(),
        playable_ref: "movie:movie-1".to_string(),
        media_source_id: "media-source-1".to_string(),
        selected_method: PlaybackMethodSnapshot::HlsTranscode,
        state,
        position_ms,
        is_paused: false,
        is_muted: false,
        volume_level: Some(80),
        runtime_ms: Some(7_200_000),
        selected_audio_track_index: Some(1),
        selected_subtitle_track_index: None,
        started_at_ms: 1_000,
        updated_at_ms: position_ms,
        last_activity_at_ms: position_ms,
        stopped_at_ms: None,
        worker_attached: true,
        transcode_execution_path: Some(TranscodeExecutionPathSnapshot {
            mode: HardwareAccelerationExecutionModeSnapshot::FullHardware,
            stack_kind: Some(HardwareAccelerationStackKindSnapshot::Videotoolbox),
            device_name: Some("Apple VideoToolbox".to_string()),
            device_path: None,
        }),
        terminal_failure_summary: None,
        active_lease_id: Some("lease-1".to_string()),
        active_lease_expires_at_ms: Some(120_000),
        primary_artwork: Some(artwork("movie-1")),
    }
}

fn session_graphql_data(field: &str, state: &str) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    root.insert(
        field.to_string(),
        serde_json::json!({
            "id": "playback-1",
            "authSessionId": "auth-session-1",
            "userId": "user-1",
            "deviceId": "device-1",
            "itemKind": "MOVIE",
            "itemId": "movie-1",
            "playableRef": "movie:movie-1",
            "mediaSourceId": "media-source-1",
            "selectedMethod": "HLS_TRANSCODE",
            "state": state,
            "positionMs": 43000,
            "isPaused": false,
            "isMuted": false,
            "volumeLevel": 85,
            "runtimeMs": 7200000,
            "selectedAudioTrackIndex": 1,
            "selectedSubtitleTrackIndex": null,
            "startedAtMs": 1000,
            "updatedAtMs": 43000,
            "lastActivityAtMs": 43000,
            "stoppedAtMs": null,
            "workerAttached": true,
            "transcodeExecutionPath": {
                "mode": "FULL_HARDWARE",
                "stackKind": "VIDEOTOOLBOX",
                "deviceName": "Apple VideoToolbox",
                "devicePath": null,
            },
            "terminalFailureSummary": null,
            "activeLeaseId": "lease-1",
            "activeLeaseExpiresAtMs": 120000,
            "primaryArtwork": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "imageType": "Primary",
                "status": "AVAILABLE",
                "source": "REMOTE",
                "url": "/artwork/movie-1/primary",
                "contentType": "image/jpeg",
                "contentLengthBytes": 2048
            }
        }),
    );
    serde_json::Value::Object(root)
}

fn bookmark_graphql_data(field: &str) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    root.insert(
        field.to_string(),
        serde_json::json!({
            "itemKind": "MOVIE",
            "itemId": "movie-1",
            "playableRef": "movie:movie-1",
            "positionMs": 123000,
            "runtimeMs": 7200000,
            "updatedAtMs": 123000,
            "resumable": true,
            "primaryArtwork": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "imageType": "Primary",
                "status": "AVAILABLE",
                "source": "REMOTE",
                "url": "/artwork/movie-1/primary",
                "contentType": "image/jpeg",
                "contentLengthBytes": 2048
            }
        }),
    );
    serde_json::Value::Object(root)
}

fn session_event(
    sequence: u64,
    event_kind: PlaybackSessionEventKindSnapshot,
    playback_session_id: &str,
    session: Option<PlaybackSessionSnapshot>,
) -> PlaybackSessionEventSnapshot {
    PlaybackSessionEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        playback_session_id: playback_session_id.to_string(),
        item_kind: Some(PlaybackItemKindSnapshot::Movie),
        item_id: Some("movie-1".to_string()),
        playable_ref: Some("movie:movie-1".to_string()),
        media_source_id: Some("media-source-1".to_string()),
        method: Some(PlaybackMethodSnapshot::HlsTranscode),
        position_ms: Some(sequence * 1_000),
        state: None,
        is_paused: None,
        is_muted: None,
        volume_level: None,
        session,
        primary_artwork: Some(artwork("movie-1")),
    }
}

fn bookmark(position_ms: u64) -> PlaybackBookmarkSnapshot {
    PlaybackBookmarkSnapshot {
        item_kind: PlaybackItemKindSnapshot::Movie,
        item_id: "movie-1".to_string(),
        playable_ref: "movie:movie-1".to_string(),
        position_ms,
        runtime_ms: Some(7_200_000),
        updated_at_ms: position_ms,
        resumable: true,
        primary_artwork: None,
    }
}

fn bookmark_event(sequence: u64, position_ms: u64) -> PlaybackBookmarkEventSnapshot {
    PlaybackBookmarkEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind: PlaybackBookmarkEventKindSnapshot::Updated,
        item_kind: PlaybackItemKindSnapshot::Movie,
        item_id: "movie-1".to_string(),
        playable_ref: "movie:movie-1".to_string(),
        position_ms,
        runtime_ms: Some(7_200_000),
        resumable: true,
        primary_artwork: Some(artwork("movie-1")),
    }
}

#[test]
fn playback_session_snapshot_decodes_current_session_query_root() {
    let data = session_graphql_data("playbackSession", "ACTIVE");

    let session =
        PlaybackSessionSnapshot::from_playback_session_graphql_data(&data).expect("session");
    let root = PlaybackSessionSnapshot::playback_session_graphql_value(&data).expect("root");

    assert_eq!(session.state, PlaybackStateSnapshot::Active);
    assert_eq!(
        root.pointer("/activeLeaseId")
            .and_then(serde_json::Value::as_str),
        Some("lease-1")
    );
}

#[test]
fn playback_session_snapshot_decodes_progress_mutation_root() {
    let data = session_graphql_data("reportPlaybackProgress", "ACTIVE");

    let session = PlaybackSessionSnapshot::from_report_progress_graphql_data(&data)
        .expect("progress session");
    let root =
        PlaybackSessionSnapshot::report_progress_graphql_value(&data).expect("progress root");

    assert_eq!(session.state, PlaybackStateSnapshot::Active);
    assert_eq!(
        root.pointer("/primaryArtwork/contentLengthBytes")
            .and_then(serde_json::Value::as_u64),
        Some(2048)
    );
}

#[test]
fn playback_session_snapshot_decodes_ping_mutation_root() {
    let data = session_graphql_data("pingPlaybackSession", "ACTIVE");

    let session = PlaybackSessionSnapshot::from_ping_graphql_data(&data).expect("ping session");
    let root = PlaybackSessionSnapshot::ping_graphql_value(&data).expect("ping root");

    assert_eq!(session.state, PlaybackStateSnapshot::Active);
    assert_eq!(
        root.pointer("/activeLeaseExpiresAtMs")
            .and_then(serde_json::Value::as_u64),
        Some(120000)
    );
}

#[test]
fn playback_session_snapshot_decodes_end_mutation_root() {
    let data = session_graphql_data("endPlaybackSession", "ENDED");

    let session = PlaybackSessionSnapshot::from_end_graphql_data(&data).expect("ended session");
    let root = PlaybackSessionSnapshot::end_graphql_value(&data).expect("end root");

    assert_eq!(session.state, PlaybackStateSnapshot::Ended);
    assert_eq!(
        root.pointer("/transcodeExecutionPath/stackKind")
            .and_then(serde_json::Value::as_str),
        Some("VIDEOTOOLBOX")
    );
}

#[test]
fn playback_bookmark_snapshot_decodes_media_query_root() {
    let data = bookmark_graphql_data("playbackBookmark");

    let bookmark =
        PlaybackBookmarkSnapshot::from_playback_bookmark_graphql_data(&data).expect("bookmark");
    let root =
        PlaybackBookmarkSnapshot::playback_bookmark_graphql_value(&data).expect("bookmark root");

    assert_eq!(bookmark.position_ms, 123_000);
    assert_eq!(
        root.pointer("/primaryArtwork/contentLengthBytes")
            .and_then(serde_json::Value::as_u64),
        Some(2048)
    );
}

#[test]
fn playback_bookmark_snapshot_decodes_playable_query_root() {
    let data = bookmark_graphql_data("playbackBookmarkForPlayable");

    let bookmark =
        PlaybackBookmarkSnapshot::from_playback_bookmark_for_playable_graphql_data(&data)
            .expect("bookmark for playable");

    assert_eq!(bookmark.playable_ref, "movie:movie-1");
}

#[test]
fn playback_bookmark_snapshot_decodes_set_position_mutation_root() {
    let data = bookmark_graphql_data("setPlaybackBookmarkPositionForPlayable");

    let bookmark = PlaybackBookmarkSnapshot::from_set_position_for_playable_graphql_data(&data)
        .expect("updated bookmark");
    let root = PlaybackBookmarkSnapshot::set_position_for_playable_graphql_value(&data)
        .expect("updated bookmark root");

    assert!(bookmark.resumable);
    assert_eq!(
        root.pointer("/primaryArtwork/libraryRootId")
            .and_then(serde_json::Value::as_str),
        Some("root-1")
    );
}

#[test]
fn playback_bookmark_snapshot_rejects_missing_query_root() {
    let error =
        PlaybackBookmarkSnapshot::from_playback_bookmark_graphql_data(&serde_json::json!({}))
            .expect_err("missing bookmark field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include playbackBookmark"
    );
}

#[test]
fn playback_session_projection_can_bootstrap_from_current_sessions() {
    let mut projection = PlaybackSessionProjectionState::default();

    projection.replace_sessions([
        session("playback-1", 1_000, PlaybackStateSnapshot::Active),
        session("playback-2", 2_000, PlaybackStateSnapshot::Idle),
    ]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("playback-2")
            .expect("projected playback session")
            .session
            .position_ms,
        2_000
    );
}

#[test]
fn playback_session_projection_applies_events_with_session_snapshots() {
    let mut projection = PlaybackSessionProjectionState::default();

    assert!(projection.apply_event(session_event(
        1,
        PlaybackSessionEventKindSnapshot::Started,
        "playback-1",
        Some(session("playback-1", 1_000, PlaybackStateSnapshot::Active)),
    )));

    let projected = projection
        .get("playback-1")
        .expect("projected playback session");
    assert_eq!(projected.sequence, 1);
    assert_eq!(
        projected.session.selected_method,
        PlaybackMethodSnapshot::HlsTranscode
    );
    assert_eq!(
        projected
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.url.as_deref()),
        Some("/artwork/movie-1/primary")
    );
    assert_eq!(
        projected
            .primary_artwork
            .as_ref()
            .map(|artwork| artwork.library_root_id.as_str()),
        Some("root-1")
    );
    assert_eq!(
        projected
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.content_length_bytes),
        Some(2048)
    );
}

#[test]
fn playback_session_projection_applies_partial_progress_to_known_session() {
    let mut projection = PlaybackSessionProjectionState::default();
    projection.replace_session(session("playback-1", 1_000, PlaybackStateSnapshot::Active));

    let mut event = session_event(
        2,
        PlaybackSessionEventKindSnapshot::ProgressReported,
        "playback-1",
        None,
    );
    event.position_ms = Some(42_000);
    event.state = Some(PlaybackStateSnapshot::Idle);
    event.is_paused = Some(true);

    assert!(projection.apply_event(event));

    let projected = projection
        .get("playback-1")
        .expect("projected playback session");
    assert_eq!(projected.sequence, 2);
    assert_eq!(projected.session.position_ms, 42_000);
    assert_eq!(projected.session.state, PlaybackStateSnapshot::Idle);
    assert!(projected.session.is_paused);
}

#[test]
fn playback_session_projection_marks_known_session_ended_from_partial_event() {
    let mut projection = PlaybackSessionProjectionState::default();
    projection.replace_session(session("playback-1", 1_000, PlaybackStateSnapshot::Active));

    assert!(projection.apply_event(session_event(
        3,
        PlaybackSessionEventKindSnapshot::Ended,
        "playback-1",
        None,
    )));

    assert_eq!(
        projection
            .get("playback-1")
            .expect("projected playback session")
            .session
            .state,
        PlaybackStateSnapshot::Ended
    );
}

#[test]
fn playback_session_projection_ignores_stale_events_for_existing_sessions() {
    let mut projection = PlaybackSessionProjectionState::default();

    assert!(projection.apply_event(session_event(
        5,
        PlaybackSessionEventKindSnapshot::ProgressReported,
        "playback-1",
        Some(session("playback-1", 50_000, PlaybackStateSnapshot::Active)),
    )));
    assert!(!projection.apply_event(session_event(
        4,
        PlaybackSessionEventKindSnapshot::ProgressReported,
        "playback-1",
        Some(session("playback-1", 4_000, PlaybackStateSnapshot::Idle)),
    )));

    let projected = projection
        .get("playback-1")
        .expect("projected playback session");
    assert_eq!(projected.sequence, 5);
    assert_eq!(projected.session.position_ms, 50_000);
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn playback_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "playbackEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "eventKind": "PROGRESS_REPORTED",
            "playbackSessionId": "playback-1",
            "itemKind": "MOVIE",
            "itemId": "movie-1",
            "playableRef": "movie:movie-1",
            "mediaSourceId": "media-source-1",
            "method": "HLS_TRANSCODE",
            "positionMs": 43000,
            "state": "ACTIVE",
            "isPaused": false,
            "isMuted": false,
            "volumeLevel": 85,
            "session": {
                "id": "playback-1",
                "authSessionId": "auth-session-1",
                "userId": "user-1",
                "deviceId": "device-1",
                "authSession": {
                    "id": "auth-session-1",
                    "revoked": false
                },
                "device": {
                    "id": "device-1",
                    "name": "Living Room"
                },
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "playableRef": "movie:movie-1",
                "mediaSourceId": "media-source-1",
                "selectedMethod": "HLS_TRANSCODE",
                "state": "ACTIVE",
                "positionMs": 43000,
                "isPaused": false,
                "isMuted": false,
                "volumeLevel": 85,
                "runtimeMs": 7200000,
                "selectedAudioTrackIndex": 1,
                "selectedSubtitleTrackIndex": null,
                "startedAtMs": 1000,
                "updatedAtMs": 43000,
                "lastActivityAtMs": 43000,
                "stoppedAtMs": null,
                "workerAttached": true,
                "terminalFailureSummary": null,
                "activeLeaseId": "lease-1",
                "activeLeaseExpiresAtMs": 120000
            },
            "primaryArtwork": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "imageType": "Primary",
                "status": "AVAILABLE",
                "source": "REMOTE",
                "url": "/artwork/movie-1/primary",
                "contentType": "image/jpeg",
                "contentLengthBytes": 2048
            }
        }]
    });

    let (_, events) = PlaybackEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(
        events[0].event_kind,
        PlaybackSessionEventKindSnapshot::ProgressReported
    );
    assert_eq!(
        events[0]
            .session
            .as_ref()
            .map(|session| session.position_ms),
        Some(43_000)
    );
    assert_eq!(
        events[0]
            .primary_artwork
            .as_ref()
            .map(|artwork| artwork.library_root_id.as_str()),
        Some("root-1")
    );
    assert_eq!(
        events[0]
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.content_length_bytes),
        Some(2048)
    );
}

#[test]
fn playback_event_history_batch_rejects_missing_field() {
    let error = PlaybackEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL playbackEventHistory response did not include playbackEventHistory"
    );
}

#[test]
fn playback_bookmark_projection_can_bootstrap_from_current_bookmarks() {
    let mut projection = PlaybackBookmarkProjectionState::default();

    projection.replace_bookmarks([bookmark(12_000)]);

    assert_eq!(
        projection
            .get("movie:movie-1")
            .expect("projected bookmark")
            .bookmark
            .position_ms,
        12_000
    );
}

#[test]
fn playback_bookmark_projection_applies_updated_events() {
    let mut projection = PlaybackBookmarkProjectionState::default();

    assert!(projection.apply_event(bookmark_event(8, 88_000)));

    let projected = projection.get("movie:movie-1").expect("projected bookmark");
    assert_eq!(projected.sequence, 8);
    assert_eq!(projected.bookmark.position_ms, 88_000);
    assert_eq!(
        projected
            .bookmark
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.url.as_deref()),
        Some("/artwork/movie-1/primary")
    );
    assert_eq!(
        projected
            .bookmark
            .primary_artwork
            .as_ref()
            .map(|artwork| artwork.library_root_id.as_str()),
        Some("root-1")
    );
    assert_eq!(
        projected
            .bookmark
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.content_length_bytes),
        Some(2048)
    );
}

#[test]
fn playback_bookmark_projection_ignores_stale_events_for_existing_bookmarks() {
    let mut projection = PlaybackBookmarkProjectionState::default();

    assert!(projection.apply_event(bookmark_event(10, 100_000)));
    assert!(!projection.apply_event(bookmark_event(9, 9_000)));

    let projected = projection.get("movie:movie-1").expect("projected bookmark");
    assert_eq!(projected.sequence, 10);
    assert_eq!(projected.bookmark.position_ms, 100_000);
    assert_eq!(projection.latest_sequence(), Some(10));
}

#[test]
fn playback_bookmark_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "playbackBookmarkEventHistory": [{
            "sequence": 11,
            "occurredAtMs": 1100,
            "eventKind": "UPDATED",
            "itemKind": "MOVIE",
            "itemId": "movie-1",
            "playableRef": "movie:movie-1",
            "positionMs": 123000,
            "runtimeMs": 7200000,
            "resumable": true,
            "primaryArtwork": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "imageType": "Primary",
                "status": "AVAILABLE",
                "source": "REMOTE",
                "url": "/artwork/movie-1/primary",
                "contentType": "image/jpeg",
                "contentLengthBytes": 2048
            }
        }]
    });

    let (_, events) = PlaybackBookmarkEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 11);
    assert_eq!(
        events[0].event_kind,
        PlaybackBookmarkEventKindSnapshot::Updated
    );
    assert_eq!(events[0].position_ms, 123_000);
    assert_eq!(
        events[0]
            .primary_artwork
            .as_ref()
            .map(|artwork| artwork.library_root_id.as_str()),
        Some("root-1")
    );
    assert_eq!(
        events[0]
            .primary_artwork
            .as_ref()
            .and_then(|artwork| artwork.content_length_bytes),
        Some(2048)
    );
}

#[test]
fn playback_bookmark_event_history_batch_rejects_missing_field() {
    let error = PlaybackBookmarkEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL playbackBookmarkEventHistory response did not include playbackBookmarkEventHistory"
    );
}
