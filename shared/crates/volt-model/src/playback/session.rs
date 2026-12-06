use serde::{Deserialize, Serialize};

use crate::common::time::TimestampMs;
use crate::identity::ids::{
    DeviceId, LibraryId, MediaSourceId, PlaybackSessionId, SessionId, StreamLeaseId, UserId,
};
use crate::media_runtime::TranscodeExecutionPath;
use crate::playback::model::{
    PlaybackAudioTrackOption, PlaybackItemKind, PlaybackMethod, PlaybackSubtitleTrackOption,
    PlaybackTrackSwitchPolicy,
};
use crate::playback::state::PlaybackState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamRouteScope {
    File,
    Hls,
}

impl StreamRouteScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Hls => "hls",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "file" => Some(Self::File),
            "hls" => Some(Self::Hls),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamLease {
    pub id: StreamLeaseId,
    pub playback_session_id: PlaybackSessionId,
    pub route_scope: StreamRouteScope,
    pub media_time_origin_ms: TimestampMs,
    pub requested_position_ms: TimestampMs,
    pub created_at_ms: TimestampMs,
    pub last_accessed_at_ms: TimestampMs,
    pub expires_at_ms: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamDeliveryUrls {
    pub file_url: Option<String>,
    pub master_manifest_url: Option<String>,
    pub variant_manifest_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeekAlignment {
    Keyframe,
    Approximate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSession {
    pub id: PlaybackSessionId,
    pub auth_session_id: SessionId,
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub media_source_id: MediaSourceId,
    pub selected_method: PlaybackMethod,
    pub state: PlaybackState,
    pub position_ms: u64,
    #[serde(default)]
    pub is_paused: bool,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub volume_level: Option<u32>,
    pub runtime_ms: Option<u64>,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
    pub started_at_ms: TimestampMs,
    pub updated_at_ms: TimestampMs,
    pub last_activity_at_ms: TimestampMs,
    pub stopped_at_ms: Option<TimestampMs>,
    pub worker_attached: bool,
    #[serde(default)]
    pub transcode_execution_path: Option<TranscodeExecutionPath>,
    pub terminal_failure_summary: Option<String>,
    pub active_lease_id: Option<StreamLeaseId>,
    pub active_lease_expires_at_ms: Option<TimestampMs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackStartPayload {
    pub session: PlaybackSession,
    pub lease: StreamLease,
    pub delivery: StreamDeliveryUrls,
    pub audio_tracks: Vec<PlaybackAudioTrackOption>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicy,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    pub bookmark_position_ms: Option<u64>,
    pub client_start_offset_ms: u64,
    pub seek_alignment: Option<SeekAlignment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSeekPayload {
    pub session: PlaybackSession,
    pub lease: StreamLease,
    pub delivery: StreamDeliveryUrls,
    pub audio_tracks: Vec<PlaybackAudioTrackOption>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicy,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    pub client_start_offset_ms: u64,
    pub bookmark_position_ms: Option<u64>,
    pub seek_alignment: Option<SeekAlignment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivePlaybackSession {
    pub session: PlaybackSession,
    pub lease: StreamLease,
    pub delivery: StreamDeliveryUrls,
    pub audio_tracks: Vec<PlaybackAudioTrackOption>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicy,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackStarted {
    pub playback_session_id: PlaybackSessionId,
    #[serde(default)]
    pub position_ms: u64,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub media_source_id: MediaSourceId,
    pub method: PlaybackMethod,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackProgressReported {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
    #[serde(default)]
    pub state: Option<PlaybackState>,
    #[serde(default)]
    pub is_paused: Option<bool>,
    #[serde(default)]
    pub is_muted: Option<bool>,
    #[serde(default)]
    pub volume_level: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackBookmarkUpdated {
    pub user_id: UserId,
    pub library_root_id: LibraryId,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub resumable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSeeked {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackEnded {
    pub playback_session_id: PlaybackSessionId,
    pub position_ms: u64,
}
