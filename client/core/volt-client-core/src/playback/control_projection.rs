use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::artwork::projection::PrimaryArtworkSnapshot;
use crate::playback::projection::{PlaybackMethodSnapshot, PlaybackSessionSnapshot};

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackReasonCodeSnapshot {
    NoAvailableSource,
    SourceProbePending,
    SourceUnavailable,
    MetadataIncomplete,
    DirectFileNotSupported,
    HlsFmp4NotSupported,
    UnsupportedContainer,
    UnsupportedVideoCodec,
    UnsupportedAudioCodec,
    UnsupportedSubtitleSelection,
    SubtitleBurnInRequired,
    SubtitleArtifactPending,
    RemoteBitrateExceeded,
    WorkerCapacityExhausted,
    TranscodingRequired,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackTrackSwitchPolicySnapshot {
    Seamless,
    RestartPlayback,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackSubtitleTrackStatusSnapshot {
    Ready,
    Pending,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackSubtitleRenderModeSnapshot {
    NativeText,
    BurnIn,
    Unsupported,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StreamRouteScopeSnapshot {
    File,
    Hls,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SeekAlignmentSnapshot {
    Keyframe,
    Approximate,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackDecisionSourceSnapshot {
    pub media_source_id: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscodePlanSummarySnapshot {
    pub required: bool,
    pub video_mode: String,
    pub video_tone_mapping: Option<String>,
    pub target_video_ref_frames: Option<u32>,
    pub target_video_level: Option<String>,
    pub target_video_width: Option<u32>,
    pub target_video_height: Option<u32>,
    pub target_video_bitrate_bps: Option<u64>,
    pub target_audio_bitrate_bps: Option<u64>,
    pub target_audio_sample_rate_hz: Option<u32>,
    pub target_audio_channels: Option<u32>,
    pub audio_mode: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackAudioTrackOptionSnapshot {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub channels: Option<u32>,
    pub bitrate_bps: Option<u64>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub channel_layout: Option<String>,
    pub is_default: bool,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSubtitleTrackOptionSnapshot {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub title: Option<String>,
    pub delivery_kind: String,
    pub status: PlaybackSubtitleTrackStatusSnapshot,
    pub render_mode: PlaybackSubtitleRenderModeSnapshot,
    pub switch_policy: PlaybackTrackSwitchPolicySnapshot,
    pub requires_transcode: bool,
    pub delivery_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackDecisionSnapshot {
    pub id: String,
    pub media_id: String,
    pub playable_ref: Option<String>,
    pub recommended_method: PlaybackMethodSnapshot,
    pub candidate_methods: Vec<PlaybackMethodSnapshot>,
    pub reason_codes: Vec<PlaybackReasonCodeSnapshot>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub media_source: Option<PlaybackDecisionSourceSnapshot>,
    pub transcode_plan_summary: Option<TranscodePlanSummarySnapshot>,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionSnapshot>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicySnapshot,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StreamLeaseSnapshot {
    pub id: String,
    pub playback_session_id: String,
    pub route_scope: StreamRouteScopeSnapshot,
    pub media_time_origin_ms: u64,
    pub requested_position_ms: u64,
    pub created_at_ms: u64,
    pub last_accessed_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StreamDeliveryUrlsSnapshot {
    pub file_url: Option<String>,
    pub master_manifest_url: Option<String>,
    pub variant_manifest_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackControlPayloadSnapshot {
    pub bookmark_position_ms: Option<u64>,
    pub client_start_offset_ms: u64,
    pub seek_alignment: Option<SeekAlignmentSnapshot>,
    pub lease: StreamLeaseSnapshot,
    pub delivery: StreamDeliveryUrlsSnapshot,
    pub session: PlaybackSessionSnapshot,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionSnapshot>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicySnapshot,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActivePlaybackSessionSnapshot {
    pub session: PlaybackSessionSnapshot,
    pub lease: StreamLeaseSnapshot,
    pub delivery: StreamDeliveryUrlsSnapshot,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionSnapshot>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicySnapshot,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionSnapshot>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackControlDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl PlaybackDecisionSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "playbackDecision")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaybackControlDecodeError> {
        decode_graphql_field(data, "playbackDecision")
    }

    pub fn from_playable_graphql_data(data: &Value) -> Result<Self, PlaybackControlDecodeError> {
        decode_graphql_field(data, "playbackDecisionForPlayable")
    }
}

impl PlaybackControlPayloadSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaybackControlDecodeError> {
        Self::start_graphql_value(data)
    }

    pub fn start_graphql_value(data: &Value) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "startPlayback")
    }

    pub fn playable_start_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "startPlaybackForPlayable")
    }

    pub fn seek_graphql_value(data: &Value) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "seekPlaybackSession")
    }

    pub fn from_start_graphql_data(data: &Value) -> Result<Self, PlaybackControlDecodeError> {
        decode_graphql_field(data, "startPlayback")
    }

    pub fn from_playable_start_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackControlDecodeError> {
        decode_graphql_field(data, "startPlaybackForPlayable")
    }

    pub fn from_seek_graphql_data(data: &Value) -> Result<Self, PlaybackControlDecodeError> {
        decode_graphql_field(data, "seekPlaybackSession")
    }
}

impl ActivePlaybackSessionSnapshot {
    pub fn active_sessions_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "activePlaybackSessions")
    }

    pub fn active_sessions_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackControlDecodeError> {
        decode_graphql_field_value(data, "activePlaybackSessionsForPlayable")
    }

    pub fn from_active_sessions_graphql_data(
        data: &Value,
    ) -> Result<Vec<Self>, PlaybackControlDecodeError> {
        decode_graphql_field(data, "activePlaybackSessions")
    }

    pub fn from_active_sessions_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Vec<Self>, PlaybackControlDecodeError> {
        decode_graphql_field(data, "activePlaybackSessionsForPlayable")
    }
}

fn decode_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, PlaybackControlDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| PlaybackControlDecodeError::InvalidPayload { field, source })
}

fn decode_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, PlaybackControlDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(PlaybackControlDecodeError::MissingField { field })
}
