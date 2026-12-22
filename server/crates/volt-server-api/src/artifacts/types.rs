use async_graphql::{ComplexObject, Context, Enum, InputObject, SimpleObject};
use volt_server_core::artifacts::model::{
    SeekArtifactDeriveReport, SeekArtifactRecord, SeekArtifactStatus, SubtitleArtifactDeriveReport,
    SubtitleArtifactStatus, SubtitleArtifactSummary, TrickplayArtifactDeriveReport,
    TrickplayArtifactRecord, TrickplayArtifactStatus,
};

use crate::library::types::{SubtitleDeliveryKindType, may_see_file_locations};
use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum ArtifactEventKindType {
    SubtitleArtifactsDerived,
    SubtitleArtifactUploaded,
    SubtitleArtifactDeleted,
    SeekArtifactsDerived,
    TrickplayArtifactsDerived,
}

#[derive(Debug, Clone, Default, InputObject)]
pub struct ArtifactEventFilterInput {
    pub root_id: Option<String>,
    pub item_id: Option<String>,
    pub media_source_id: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ArtifactEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<ArtifactEventFilterInput>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SubtitleArtifactDeriveReportType {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeekArtifactDeriveReportType {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct TrickplayArtifactDeriveReportType {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeekArtifactCountsType {
    pub ready: u32,
    pub pending: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ArtifactSubtitleDeriveEventType {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ArtifactMediaSourceDeriveEventType {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ArtifactSubtitleArtifactEventType {
    pub item_id: String,
    pub library_root_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ArtifactEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: ArtifactEventKindType,
    pub root_id: Option<String>,
    pub item_id: Option<String>,
    pub media_source_id: Option<String>,
    pub subtitle_artifacts: Option<ArtifactSubtitleDeriveEventType>,
    pub subtitle_artifact_uploaded: Option<ArtifactSubtitleArtifactEventType>,
    pub subtitle_artifact_deleted: Option<ArtifactSubtitleArtifactEventType>,
    pub seek_artifacts: Option<ArtifactMediaSourceDeriveEventType>,
    pub trickplay_artifacts: Option<ArtifactMediaSourceDeriveEventType>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum SubtitleArtifactStatusType {
    Pending,
    Ready,
    Failed,
}

impl From<SubtitleArtifactStatus> for SubtitleArtifactStatusType {
    fn from(value: SubtitleArtifactStatus) -> Self {
        match value {
            SubtitleArtifactStatus::Pending => Self::Pending,
            SubtitleArtifactStatus::Ready => Self::Ready,
            SubtitleArtifactStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum SeekArtifactStatusType {
    Pending,
    Ready,
    Failed,
    Unavailable,
}

impl From<SeekArtifactStatus> for SeekArtifactStatusType {
    fn from(value: SeekArtifactStatus) -> Self {
        match value {
            SeekArtifactStatus::Pending => Self::Pending,
            SeekArtifactStatus::Ready => Self::Ready,
            SeekArtifactStatus::Failed => Self::Failed,
            SeekArtifactStatus::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum TrickplayArtifactStatusType {
    Pending,
    Ready,
    Failed,
    Unavailable,
}

impl From<TrickplayArtifactStatus> for TrickplayArtifactStatusType {
    fn from(value: TrickplayArtifactStatus) -> Self {
        match value {
            TrickplayArtifactStatus::Pending => Self::Pending,
            TrickplayArtifactStatus::Ready => Self::Ready,
            TrickplayArtifactStatus::Failed => Self::Failed,
            TrickplayArtifactStatus::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct SubtitleAssetType {
    pub id: String,
    pub item_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub format: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub is_external: bool,
    pub delivery_kind: SubtitleDeliveryKindType,
    pub status: SubtitleArtifactStatusType,
    pub url: Option<String>,
    #[graphql(skip)]
    pub failure_summary: Option<String>,
    pub updated_at_ms: Long,
    pub failed_at_ms: Option<Long>,
}

#[ComplexObject(rename_fields = "camelCase")]
impl SubtitleAssetType {
    /// What went wrong, in the words of the program that read the file. Those often hold the
    /// folder of the file, so only the people who manage libraries see them.
    async fn failure_summary(&self, ctx: &Context<'_>) -> Option<&str> {
        self.failure_summary
            .as_deref()
            .filter(|_| may_see_file_locations(ctx))
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct DeleteSubtitleArtifactInputType {
    pub item_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DeleteSubtitleArtifactPayloadType {
    pub deleted: bool,
    pub subtitles: Vec<SubtitleAssetType>,
}

impl SubtitleAssetType {
    pub fn from_summary(item_id: &str, value: SubtitleArtifactSummary) -> Self {
        let is_ready = value.status == SubtitleArtifactStatus::Ready;
        let is_external = matches!(
            value.delivery_kind,
            volt_model::library::SubtitleDeliveryKind::ExternalText
                | volt_model::library::SubtitleDeliveryKind::ExternalImage
        );
        let url = is_ready.then(|| {
            format!(
                "/artifacts/subtitles/{}/{}/stream.vtt",
                value.media_source_id, value.stream_index
            )
        });
        Self {
            id: value.id,
            item_id: item_id.to_string(),
            media_source_id: value.media_source_id.to_string(),
            stream_index: value.stream_index,
            codec: value.codec,
            language: value.language,
            format: value.format,
            title: value.title,
            is_default: value.is_default,
            is_forced: value.is_forced,
            is_sdh: value.is_sdh,
            is_external,
            delivery_kind: value.delivery_kind.into(),
            status: value.status.into(),
            url,
            failure_summary: value.failure_summary,
            updated_at_ms: Long(value.updated_at_ms),
            failed_at_ms: value.failed_at_ms.map(Long),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SeekArtifactType {
    pub item_id: String,
    pub media_source_id: String,
    pub status: SeekArtifactStatusType,
    pub first_keyframe_ms: Option<u64>,
    pub last_keyframe_ms: Option<u64>,
    pub max_keyframe_gap_ms: Option<u64>,
    pub updated_at_ms: Long,
    pub failed_at_ms: Option<Long>,
}

impl SeekArtifactType {
    pub fn from_record(item_id: &str, value: SeekArtifactRecord) -> Self {
        Self {
            item_id: item_id.to_string(),
            media_source_id: value.media_source_id.to_string(),
            status: value.status.into(),
            first_keyframe_ms: value.first_keyframe_ms,
            last_keyframe_ms: value.last_keyframe_ms,
            max_keyframe_gap_ms: value.max_keyframe_gap_ms,
            updated_at_ms: Long(value.updated_at_ms),
            failed_at_ms: value.failed_at_ms.map(Long),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct TrickplayTileSetType {
    pub item_id: String,
    pub media_source_id: String,
    pub status: TrickplayArtifactStatusType,
    pub thumbnail_width_px: u32,
    pub thumbnail_height_px: u32,
    pub tile_columns: u32,
    pub tile_rows: u32,
    pub interval_ms: u64,
    pub thumbnail_count: u32,
    pub tile_count: u32,
    pub tile_url_template: String,
    pub updated_at_ms: Long,
}

impl TrickplayTileSetType {
    pub fn from_record(item_id: &str, value: TrickplayArtifactRecord) -> Self {
        let media_source_id = value.media_source_id.to_string();
        Self {
            item_id: item_id.to_string(),
            media_source_id: media_source_id.clone(),
            status: value.status.into(),
            thumbnail_width_px: value.width,
            thumbnail_height_px: value.height,
            tile_columns: value.tile_width,
            tile_rows: value.tile_height,
            interval_ms: value.interval_ms,
            thumbnail_count: value.thumbnail_count,
            tile_count: value.tile_count,
            tile_url_template: format!(
                "/artifacts/trickplay/{}/{}/{{tileIndex}}.jpg",
                media_source_id, value.width
            ),
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

impl From<SubtitleArtifactDeriveReport> for SubtitleArtifactDeriveReportType {
    fn from(value: SubtitleArtifactDeriveReport) -> Self {
        Self {
            attempted_tracks: value.attempted_tracks,
            ready_tracks: value.ready_tracks,
            failed_tracks: value.failed_tracks,
            last_media_source_id: value.last_media_source_id.map(|id| id.to_string()),
        }
    }
}

impl From<SeekArtifactDeriveReport> for SeekArtifactDeriveReportType {
    fn from(value: SeekArtifactDeriveReport) -> Self {
        Self {
            attempted_sources: value.attempted_sources,
            ready_sources: value.ready_sources,
            failed_sources: value.failed_sources,
            last_media_source_id: value.last_media_source_id.map(|id| id.to_string()),
        }
    }
}

impl From<volt_server_core::artifacts::model::SeekArtifactCounts> for SeekArtifactCountsType {
    fn from(value: volt_server_core::artifacts::model::SeekArtifactCounts) -> Self {
        Self {
            ready: value.ready,
            pending: value.pending,
            failed: value.failed,
        }
    }
}

impl From<TrickplayArtifactDeriveReport> for TrickplayArtifactDeriveReportType {
    fn from(value: TrickplayArtifactDeriveReport) -> Self {
        Self {
            attempted_sources: value.attempted_sources,
            ready_sources: value.ready_sources,
            failed_sources: value.failed_sources,
            last_media_source_id: value.last_media_source_id.map(|id| id.to_string()),
        }
    }
}
