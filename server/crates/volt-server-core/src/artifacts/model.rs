use volt_model::identity::ids::MediaSourceId;
use volt_model::library::SubtitleDeliveryKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleArtifactStatus {
    Pending,
    Ready,
    Failed,
}

impl SubtitleArtifactStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "ready" => Some(Self::Ready),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleArtifactRecord {
    pub media_source_id: MediaSourceId,
    pub stream_index: u32,
    pub source_revision: String,
    pub subtitle_source_path: String,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub delivery_kind: SubtitleDeliveryKind,
    pub status: SubtitleArtifactStatus,
    pub format: Option<String>,
    pub artifact_path: Option<String>,
    pub failure_summary: Option<String>,
    pub updated_at_ms: u64,
    pub failed_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleArtifactSummary {
    pub id: String,
    pub media_source_id: MediaSourceId,
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub delivery_kind: SubtitleDeliveryKind,
    pub status: SubtitleArtifactStatus,
    pub format: Option<String>,
    pub failure_summary: Option<String>,
    pub updated_at_ms: u64,
    pub failed_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleArtifactDeriveReport {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekArtifactStatus {
    Pending,
    Ready,
    Failed,
    Unavailable,
}

impl SeekArtifactStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "ready" => Some(Self::Ready),
            "failed" => Some(Self::Failed),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactRecord {
    pub media_source_id: MediaSourceId,
    pub source_revision: String,
    pub container: Option<String>,
    pub status: SeekArtifactStatus,
    pub seek_points_ms: Vec<u64>,
    pub first_keyframe_ms: Option<u64>,
    pub last_keyframe_ms: Option<u64>,
    pub max_keyframe_gap_ms: Option<u64>,
    pub failure_summary: Option<String>,
    pub updated_at_ms: u64,
    pub failed_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactSummary {
    pub status: SeekArtifactStatus,
    pub first_keyframe_ms: Option<u64>,
    pub last_keyframe_ms: Option<u64>,
    pub max_keyframe_gap_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactDeriveReport {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactCounts {
    pub ready: u32,
    pub pending: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrickplayArtifactStatus {
    Pending,
    Ready,
    Failed,
    Unavailable,
}

impl TrickplayArtifactStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "ready" => Some(Self::Ready),
            "failed" => Some(Self::Failed),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrickplayArtifactRecord {
    pub media_source_id: MediaSourceId,
    pub source_revision: String,
    pub status: TrickplayArtifactStatus,
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub interval_ms: u64,
    pub thumbnail_count: u32,
    pub tile_count: u32,
    pub output_dir: String,
    pub failure_summary: Option<String>,
    pub updated_at_ms: u64,
    pub failed_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrickplayArtifactDeriveReport {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}
