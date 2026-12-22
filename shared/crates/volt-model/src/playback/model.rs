use serde::{Deserialize, Serialize};

use crate::common::time::TimestampMs;
use crate::identity::ids::{MediaSourceId, PlaybackDecisionId, PlaybackSessionId};
use crate::library::SubtitleDeliveryKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMethod {
    DirectFile,
    HlsRemux,
    HlsTranscode,
    Unsupported,
}

impl PlaybackMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectFile => "direct_file",
            Self::HlsRemux => "hls_remux",
            Self::HlsTranscode => "hls_transcode",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "direct_file" | "direct_play" => Some(Self::DirectFile),
            "hls_remux" | "direct_stream" => Some(Self::HlsRemux),
            "hls_transcode" | "server_transcode" => Some(Self::HlsTranscode),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackItemKind {
    Movie,
    Episode,
}

impl PlaybackItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Episode => "episode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "episode" => Some(Self::Episode),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackReasonCode {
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

impl PlaybackReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoAvailableSource => "no_available_source",
            Self::SourceProbePending => "source_probe_pending",
            Self::SourceUnavailable => "source_unavailable",
            Self::MetadataIncomplete => "metadata_incomplete",
            Self::DirectFileNotSupported => "direct_file_not_supported",
            Self::HlsFmp4NotSupported => "hls_fmp4_not_supported",
            Self::UnsupportedContainer => "unsupported_container",
            Self::UnsupportedVideoCodec => "unsupported_video_codec",
            Self::UnsupportedAudioCodec => "unsupported_audio_codec",
            Self::UnsupportedSubtitleSelection => "unsupported_subtitle_selection",
            Self::SubtitleBurnInRequired => "subtitle_burn_in_required",
            Self::SubtitleArtifactPending => "subtitle_artifact_pending",
            Self::RemoteBitrateExceeded => "remote_bitrate_exceeded",
            Self::WorkerCapacityExhausted => "worker_capacity_exhausted",
            Self::TranscodingRequired => "transcoding_required",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackSubtitleTrackStatus {
    Ready,
    Pending,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackTrackSwitchPolicy {
    Seamless,
    RestartPlayback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackSubtitleRenderMode {
    NativeText,
    BurnIn,
    // Reserved for selections we can expose to clients but cannot yet render or burn in.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackAudioTrackOption {
    pub stream_index: u32,
    pub codec: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    pub language: Option<String>,
    pub channels: Option<u32>,
    #[serde(default)]
    pub bitrate_bps: Option<u64>,
    #[serde(default)]
    pub sample_rate_hz: Option<u32>,
    #[serde(default)]
    pub bit_depth: Option<u32>,
    pub channel_layout: Option<String>,
    pub is_default: bool,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSubtitleTrackOption {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub title: Option<String>,
    pub delivery_kind: SubtitleDeliveryKind,
    pub status: PlaybackSubtitleTrackStatus,
    pub render_mode: PlaybackSubtitleRenderMode,
    pub switch_policy: PlaybackTrackSwitchPolicy,
    pub requires_transcode: bool,
    pub delivery_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackVideoCodecSupport {
    pub codec: String,
    pub profiles: Vec<String>,
    pub max_level: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackAudioCodecSupport {
    pub codec: String,
    pub max_channels: Option<u32>,
    #[serde(default)]
    pub max_bitrate_bps: Option<u64>,
    #[serde(default)]
    pub max_sample_rate_hz: Option<u32>,
    #[serde(default)]
    pub max_bit_depth: Option<u32>,
}

/// Positive decoder/output capability for one Dolby Vision profile and level.
/// An empty list is deliberately not equivalent to supporting every profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackDolbyVisionSupport {
    pub profile: u32,
    pub max_level: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackProfile {
    pub browser_family: String,
    pub browser_version: Option<String>,
    pub supported_direct_play_containers: Vec<String>,
    pub supported_video_codecs: Vec<PlaybackVideoCodecSupport>,
    pub supported_audio_codecs: Vec<PlaybackAudioCodecSupport>,
    pub supports_native_hls: Option<bool>,
    pub supports_managed_hls: Option<bool>,
    pub supports_playback_rate: Option<bool>,
    pub supports_picture_in_picture: Option<bool>,
    pub supports_air_play: Option<bool>,
    pub supports_native_audio_tracks: Option<bool>,
    pub supports_text_subtitles: bool,
    pub supports_image_subtitles: bool,
    pub supports_hdr: bool,
    pub supports_dolby_vision: bool,
    #[serde(default)]
    pub supported_dolby_vision_profiles: Vec<PlaybackDolbyVisionSupport>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    #[serde(default)]
    pub max_video_bit_depth: Option<u32>,
    #[serde(default)]
    pub max_video_frame_rate_millifps: Option<u32>,
    #[serde(default)]
    pub max_video_ref_frames: Option<u32>,
    #[serde(default)]
    pub supports_interlaced_video: Option<bool>,
    #[serde(default)]
    pub supports_video_rotation: Option<bool>,
    #[serde(default)]
    pub supports_anamorphic_video: Option<bool>,
    pub max_bitrate_bps: Option<u64>,
    pub bandwidth_hint_bps: Option<u64>,
    pub supports_hls_fmp4: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackDecisionInput {
    pub media_id: String,
    /// Plays exactly this file. Without it the viewer's remembered version plays, or
    /// the best one the device can handle.
    #[serde(default)]
    pub media_source_id: Option<MediaSourceId>,
    pub playback_profile: PlaybackProfile,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPlaybackInput {
    pub decision_id: PlaybackDecisionId,
    pub start_position_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPlaybackForPlayableInput {
    pub playable_ref: String,
    #[serde(default)]
    pub media_source_id: Option<MediaSourceId>,
    pub playback_profile: PlaybackProfile,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
    pub start_position_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeekPlaybackInput {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackProgressInput {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
    #[serde(default)]
    pub is_paused: Option<bool>,
    #[serde(default)]
    pub is_muted: Option<bool>,
    #[serde(default)]
    pub volume_level: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingPlaybackSessionInput {
    pub playback_session_id: PlaybackSessionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndPlaybackSessionInput {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackBookmark {
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: TimestampMs,
    pub resumable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackDecisionSource {
    pub media_source_id: MediaSourceId,
    pub display_name: String,
}

/// One file of a movie or episode, and how it would play on the asking device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayableVersion {
    pub media_source_id: MediaSourceId,
    pub file_name: String,
    /// "Director's Cut", when the file name says so.
    pub edition: Option<String>,
    pub file_size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    pub bitrate_bps: Option<u64>,
    pub video_codec: Option<String>,
    /// "4K", "HDR" and the other badges a title shows.
    pub media_features: Vec<String>,
    pub method: PlaybackMethod,
    /// The viewer picked this version before.
    pub is_chosen: bool,
    /// Pressing Play now plays this version.
    pub is_selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscodePlanSummary {
    pub required: bool,
    pub video_mode: String,
    #[serde(default)]
    pub video_tone_mapping: Option<String>,
    #[serde(default)]
    pub target_video_ref_frames: Option<u32>,
    #[serde(default)]
    pub target_video_level: Option<String>,
    #[serde(default)]
    pub target_video_width: Option<u32>,
    #[serde(default)]
    pub target_video_height: Option<u32>,
    #[serde(default)]
    pub target_video_bitrate_bps: Option<u64>,
    #[serde(default)]
    pub target_audio_bitrate_bps: Option<u64>,
    #[serde(default)]
    pub target_audio_sample_rate_hz: Option<u32>,
    #[serde(default)]
    pub target_audio_channels: Option<u32>,
    pub audio_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackDecision {
    pub id: PlaybackDecisionId,
    pub media_id: String,
    pub recommended_method: PlaybackMethod,
    pub candidate_methods: Vec<PlaybackMethod>,
    pub reason_codes: Vec<PlaybackReasonCode>,
    pub media_source: Option<PlaybackDecisionSource>,
    pub audio_tracks: Vec<PlaybackAudioTrackOption>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicy,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    pub transcode_plan_summary: Option<TranscodePlanSummary>,
}

#[cfg(test)]
mod tests {
    use super::{PlaybackSubtitleRenderMode, PlaybackTrackSwitchPolicy};

    #[test]
    fn playback_subtitle_render_mode_serializes_as_snake_case() {
        let value = serde_json::to_string(&PlaybackSubtitleRenderMode::NativeText)
            .expect("subtitle render mode should serialize");
        assert_eq!(value, "\"native_text\"");
    }

    #[test]
    fn playback_track_switch_policy_serializes_as_snake_case() {
        let value = serde_json::to_string(&PlaybackTrackSwitchPolicy::RestartPlayback)
            .expect("track switch policy should serialize");
        assert_eq!(value, "\"restart_playback\"");
    }
}
