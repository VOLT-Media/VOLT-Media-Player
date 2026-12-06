use serde_json::{Map, Value, json};
use volt_client_core::playback::control_projection::{
    ActivePlaybackSessionSnapshot, PlaybackControlPayloadSnapshot, PlaybackDecisionSnapshot,
    PlaybackReasonCodeSnapshot, PlaybackTrackSwitchPolicySnapshot, SeekAlignmentSnapshot,
};
use volt_client_core::playback::projection::{
    HardwareAccelerationExecutionModeSnapshot, HardwareAccelerationStackKindSnapshot,
    PlaybackMethodSnapshot,
};

fn artwork_json() -> Value {
    json!({
        "itemKind": "MOVIE",
        "itemId": "movie-1",
        "libraryRootId": "root-1",
        "imageType": "Primary",
        "status": "AVAILABLE",
        "source": "REMOTE",
        "url": "/artwork/movie-1/primary",
        "contentType": "image/jpeg",
        "contentLengthBytes": 2048,
    })
}

fn audio_tracks_json() -> Value {
    json!([
        {
            "streamIndex": 1,
            "codec": "aac",
            "profile": "LC",
            "language": "eng",
            "channels": 2,
            "bitrateBps": 128000,
            "sampleRateHz": 48000,
            "bitDepth": null,
            "channelLayout": "stereo",
            "isDefault": true,
            "title": "English",
        }
    ])
}

fn subtitle_tracks_json() -> Value {
    json!([
        {
            "streamIndex": 2,
            "codec": "srt",
            "language": "eng",
            "isDefault": false,
            "isForced": false,
            "isSdh": false,
            "title": "English",
            "deliveryKind": "EXTERNAL_TEXT",
            "status": "READY",
            "renderMode": "NATIVE_TEXT",
            "switchPolicy": "SEAMLESS",
            "requiresTranscode": false,
            "deliveryUrl": "/subtitles/2",
        }
    ])
}

fn session_json() -> Value {
    json!({
        "id": "playback-1",
        "authSessionId": "auth-session-1",
        "userId": "user-1",
        "deviceId": "device-1",
        "itemKind": "MOVIE",
        "itemId": "movie-1",
        "playableRef": "movie:movie-1",
        "mediaSourceId": "media-source-1",
        "selectedMethod": "HLS_TRANSCODE",
        "state": "ACTIVE",
        "positionMs": 1500,
        "isPaused": false,
        "isMuted": false,
        "volumeLevel": 80,
        "runtimeMs": 7200000,
        "selectedAudioTrackIndex": 1,
        "selectedSubtitleTrackIndex": null,
        "startedAtMs": 1000,
        "updatedAtMs": 1500,
        "lastActivityAtMs": 1500,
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
        "primaryArtwork": artwork_json(),
    })
}

fn control_payload_json(field: &str) -> Value {
    let mut root = Map::new();
    root.insert(
        field.to_string(),
        json!({
            "bookmarkPositionMs": 1200,
            "clientStartOffsetMs": 300,
            "seekAlignment": "KEYFRAME",
            "lease": {
                "id": "lease-1",
                "playbackSessionId": "playback-1",
                "routeScope": "HLS",
                "mediaTimeOriginMs": 1000,
                "requestedPositionMs": 1200,
                "createdAtMs": 1000,
                "lastAccessedAtMs": 1300,
                "expiresAtMs": 120000,
            },
            "delivery": {
                "fileUrl": null,
                "masterManifestUrl": "/streams/playback-1/master.m3u8",
                "variantManifestUrl": "/streams/playback-1/variant.m3u8",
            },
            "session": session_json(),
            "audioTracks": audio_tracks_json(),
            "audioTrackSwitchPolicy": "RESTART_PLAYBACK",
            "subtitleTracks": subtitle_tracks_json(),
        }),
    );
    Value::Object(root)
}

fn active_sessions_json(field: &str) -> Value {
    let mut root = Map::new();
    root.insert(
        field.to_string(),
        json!([
            {
                "lease": {
                    "id": "lease-1",
                    "playbackSessionId": "playback-1",
                    "routeScope": "HLS",
                    "mediaTimeOriginMs": 1000,
                    "requestedPositionMs": 1200,
                    "createdAtMs": 1000,
                    "lastAccessedAtMs": 1300,
                    "expiresAtMs": 120000,
                },
                "delivery": {
                    "fileUrl": null,
                    "masterManifestUrl": "/streams/playback-1/master.m3u8",
                    "variantManifestUrl": "/streams/playback-1/variant.m3u8",
                },
                "session": session_json(),
                "audioTracks": audio_tracks_json(),
                "audioTrackSwitchPolicy": "RESTART_PLAYBACK",
                "subtitleTracks": subtitle_tracks_json(),
            }
        ]),
    );
    Value::Object(root)
}

#[test]
fn playback_decision_decodes_product_control_shape() {
    let data = json!({
        "playbackDecisionForPlayable": {
            "id": "decision-1",
            "mediaId": "media-source-1",
            "playableRef": "movie:movie-1",
            "recommendedMethod": "HLS_TRANSCODE",
            "candidateMethods": ["DIRECT_FILE", "HLS_TRANSCODE"],
            "reasonCodes": ["TRANSCODING_REQUIRED"],
            "primaryArtwork": artwork_json(),
            "mediaSource": {
                "mediaSourceId": "media-source-1",
                "displayName": "Main file",
            },
            "transcodePlanSummary": {
                "required": true,
                "videoMode": "TRANSCODE",
                "videoToneMapping": "HDR_TO_SDR",
                "targetVideoRefFrames": 4,
                "targetVideoLevel": "4.1",
                "targetVideoWidth": 1920,
                "targetVideoHeight": 1080,
                "targetVideoBitrateBps": 8000000,
                "targetAudioBitrateBps": 160000,
                "targetAudioSampleRateHz": 48000,
                "targetAudioChannels": 2,
                "audioMode": "TRANSCODE",
            },
            "audioTracks": audio_tracks_json(),
            "audioTrackSwitchPolicy": "RESTART_PLAYBACK",
            "subtitleTracks": subtitle_tracks_json(),
        }
    });

    let decision =
        PlaybackDecisionSnapshot::from_playable_graphql_data(&data).expect("playback decision");

    assert_eq!(
        decision.recommended_method,
        PlaybackMethodSnapshot::HlsTranscode
    );
    assert_eq!(
        decision.reason_codes,
        vec![PlaybackReasonCodeSnapshot::TranscodingRequired]
    );
    assert_eq!(
        decision
            .primary_artwork
            .as_ref()
            .expect("primary artwork")
            .content_length_bytes,
        Some(2048)
    );
}

#[test]
fn playback_control_payload_decodes_start_root() {
    let data = control_payload_json("startPlayback");

    let payload =
        PlaybackControlPayloadSnapshot::from_start_graphql_data(&data).expect("start payload");
    let root = PlaybackControlPayloadSnapshot::start_graphql_value(&data).expect("start root");

    assert_eq!(
        payload.seek_alignment,
        Some(SeekAlignmentSnapshot::Keyframe)
    );
    assert_eq!(
        root.pointer("/session/id").and_then(Value::as_str),
        Some("playback-1")
    );
    assert_eq!(
        payload.audio_track_switch_policy,
        PlaybackTrackSwitchPolicySnapshot::RestartPlayback
    );
    assert_eq!(
        payload
            .session
            .transcode_execution_path
            .as_ref()
            .expect("execution path")
            .mode,
        HardwareAccelerationExecutionModeSnapshot::FullHardware
    );
}

#[test]
fn playback_control_payload_decodes_seek_root() {
    let data = control_payload_json("seekPlaybackSession");

    let payload =
        PlaybackControlPayloadSnapshot::from_seek_graphql_data(&data).expect("seek payload");
    let root = PlaybackControlPayloadSnapshot::seek_graphql_value(&data).expect("seek root");

    assert_eq!(
        payload
            .session
            .transcode_execution_path
            .as_ref()
            .expect("execution path")
            .stack_kind,
        Some(HardwareAccelerationStackKindSnapshot::Videotoolbox)
    );
    assert_eq!(
        root.pointer("/delivery/masterManifestUrl")
            .and_then(Value::as_str),
        Some("/streams/playback-1/master.m3u8")
    );
}

#[test]
fn active_playback_session_decodes_current_state_root() {
    let data = active_sessions_json("activePlaybackSessions");

    let sessions = ActivePlaybackSessionSnapshot::from_active_sessions_graphql_data(&data)
        .expect("active sessions");
    let root = ActivePlaybackSessionSnapshot::active_sessions_graphql_value(&data)
        .expect("active sessions root");

    assert_eq!(sessions[0].session.id, "playback-1");
    assert_eq!(
        sessions[0].audio_track_switch_policy,
        PlaybackTrackSwitchPolicySnapshot::RestartPlayback
    );
    assert_eq!(
        root.pointer("/0/delivery/variantManifestUrl")
            .and_then(Value::as_str),
        Some("/streams/playback-1/variant.m3u8")
    );
}

#[test]
fn active_playback_session_decodes_playable_scoped_root() {
    let data = active_sessions_json("activePlaybackSessionsForPlayable");

    let sessions =
        ActivePlaybackSessionSnapshot::from_active_sessions_for_playable_graphql_data(&data)
            .expect("playable active sessions");
    let root = ActivePlaybackSessionSnapshot::active_sessions_for_playable_graphql_value(&data)
        .expect("playable active sessions root");

    assert_eq!(sessions[0].session.playable_ref, "movie:movie-1");
    assert_eq!(
        root.pointer("/0/session/primaryArtwork/contentLengthBytes")
            .and_then(Value::as_u64),
        Some(2048)
    );
}
