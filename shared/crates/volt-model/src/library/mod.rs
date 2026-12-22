use serde::{Deserialize, Serialize};

use crate::identity::ids::{
    EpisodeId, IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeasonId, SeriesId,
};

pub const LIBRARY_ROOT_ADDED_TOPIC: &str = "library.root_added";
pub const LIBRARY_ROOT_REMOVED_TOPIC: &str = "library.root_removed";
pub const LIBRARY_ROOT_RENAMED_TOPIC: &str = "library.root_renamed";
pub const LIBRARY_ROOT_PATH_UPDATED_TOPIC: &str = "library.root_path_updated";
pub const LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC: &str = "library.root_collection_type_updated";
pub const LIBRARY_ROOT_ENABLED_UPDATED_TOPIC: &str = "library.root_enabled_updated";
pub const LIBRARY_ROOT_SCANNED_TOPIC: &str = "library.root_scanned";
pub const LIBRARY_SOURCES_PROBED_TOPIC: &str = "library.sources_probed";
pub const LIBRARY_METADATA_RESOLVED_TOPIC: &str = "library.metadata_resolved";
pub const LIBRARY_MOVIE_METADATA_UPDATED_TOPIC: &str = "library.movie_metadata_updated";
pub const LIBRARY_SERIES_METADATA_UPDATED_TOPIC: &str = "library.series_metadata_updated";
pub const LIBRARY_SEASON_METADATA_UPDATED_TOPIC: &str = "library.season_metadata_updated";
pub const LIBRARY_EPISODE_METADATA_UPDATED_TOPIC: &str = "library.episode_metadata_updated";
pub const LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC: &str = "library.subtitle_artifacts_derived";
pub const LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC: &str = "library.subtitle_artifact_uploaded";
pub const LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC: &str = "library.subtitle_artifact_deleted";
pub const LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC: &str = "library.seek_artifacts_derived";
pub const LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC: &str = "library.trickplay_artifacts_derived";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryItemKind {
    Movie,
    Series,
    Season,
    Episode,
}

impl LibraryItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Season => "season",
            Self::Episode => "episode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "series" => Some(Self::Series),
            "season" => Some(Self::Season),
            "episode" => Some(Self::Episode),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestStatus {
    Discovered,
    Resolved,
    Unavailable,
}

impl IngestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Resolved => "resolved",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "discovered" => Some(Self::Discovered),
            "resolved" => Some(Self::Resolved),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataStatus {
    Pending,
    Complete,
    Failed,
}

impl MetadataStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Complete => "complete",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "complete" => Some(Self::Complete),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaSourceProbeStatus {
    Pending,
    Ready,
    Failed,
}

impl MediaSourceProbeStatus {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaSourceAvailability {
    Available,
    Unavailable,
}

impl MediaSourceAvailability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "available" => Some(Self::Available),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleDeliveryKind {
    EmbeddedText,
    EmbeddedImage,
    ExternalText,
    ExternalImage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootSummary {
    pub id: LibraryId,
    pub name: String,
    pub path: String,
    pub collection_type: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootAdded {
    pub root: LibraryRootSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootRemoved {
    pub root: LibraryRootSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootRenamed {
    pub root: LibraryRootSummary,
    pub previous_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootPathUpdated {
    pub root: LibraryRootSummary,
    pub previous_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootCollectionTypeUpdated {
    pub root: LibraryRootSummary,
    pub previous_collection_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootEnabledUpdated {
    pub root: LibraryRootSummary,
    pub previous_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRootScanned {
    pub root_id: LibraryId,
    pub discovered_sources: u32,
    pub moved_sources: u32,
    pub changed_sources: u32,
    pub unavailable_sources: u32,
    pub unchanged_sources: u32,
    pub pending_probe_sources: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySourcesProbed {
    pub attempted_sources: u32,
    pub succeeded_sources: u32,
    pub failed_sources: u32,
    pub last_probed_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMetadataResolved {
    pub attempted_candidates: u32,
    pub resolved_movies: u32,
    pub resolved_episodes: u32,
    pub failed_candidates: u32,
    pub smg_enriched_movies: u32,
    pub smg_enriched_episodes: u32,
    pub local_fallback_movies: u32,
    pub local_fallback_episodes: u32,
    pub provider_misses: u32,
    pub provider_ambiguities: u32,
    pub provider_errors: u32,
    pub batch_search_requests_sent: u32,
    pub detail_hydrations_sent: u32,
    pub last_candidate_id: Option<IngestCandidateId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovieMetadataUpdated {
    pub movie_id: MovieId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub metadata_complete: bool,
    pub external_refs: Vec<MetadataExternalRef>,
    pub genres: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesMetadataUpdated {
    pub series_id: SeriesId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    pub first_aired_on: Option<String>,
    pub poster_url: Option<String>,
    pub metadata_complete: bool,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonMetadataUpdated {
    pub season_id: SeasonId,
    pub series_id: SeriesId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub season_number: u32,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeMetadataUpdated {
    pub episode_id: EpisodeId,
    pub series_id: SeriesId,
    pub season_id: SeasonId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub aired_on: Option<String>,
    pub metadata_complete: bool,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataEnrichmentState {
    LocalFallback,
    SmgEnriched,
}

impl MetadataEnrichmentState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalFallback => "local_fallback",
            Self::SmgEnriched => "smg_enriched",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "local_fallback" => Some(Self::LocalFallback),
            "smg_enriched" => Some(Self::SmgEnriched),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataExternalRef {
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySubtitleArtifactsDerived {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySubtitleArtifactUploaded {
    pub item_id: String,
    pub library_root_id: LibraryId,
    pub media_source_id: MediaSourceId,
    pub stream_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySeekArtifactsDerived {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryTrickplayArtifactsDerived {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<MediaSourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySubtitleArtifactDeleted {
    pub item_id: String,
    pub library_root_id: LibraryId,
    pub media_source_id: MediaSourceId,
    pub stream_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovieSummary {
    pub id: MovieId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub metadata_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MovieDetail {
    pub id: MovieId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub studio: Option<String>,
    pub language: Option<String>,
    pub external_refs: Vec<MetadataExternalRef>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub media_sources: Vec<MediaSourceSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesSummary {
    pub id: SeriesId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    pub metadata_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesDetail {
    pub id: SeriesId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    pub first_aired_on: Option<String>,
    pub poster_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub network: Option<String>,
    pub country: Option<String>,
    pub language: Option<String>,
    pub external_refs: Vec<MetadataExternalRef>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub seasons: Vec<SeasonDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonSummary {
    pub id: SeasonId,
    pub series_id: SeriesId,
    pub season_number: u32,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeasonDetail {
    pub id: SeasonId,
    pub series_id: SeriesId,
    pub season_number: u32,
    pub title: String,
    pub episodes: Vec<EpisodeDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeSummary {
    pub id: EpisodeId,
    pub series_id: SeriesId,
    pub season_id: SeasonId,
    pub title: String,
    pub episode_number: u32,
    pub metadata_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodeDetail {
    pub id: EpisodeId,
    pub series_id: SeriesId,
    pub season_id: SeasonId,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub aired_on: Option<String>,
    pub absolute_number: Option<u32>,
    pub is_filler: bool,
    pub is_recap: bool,
    pub external_refs: Vec<MetadataExternalRef>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub media_sources: Vec<MediaSourceSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAudioTrack {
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
pub struct MediaSubtitleTrack {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub title: Option<String>,
    pub delivery_kind: SubtitleDeliveryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAttachmentTrack {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub codec_tag: Option<String>,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
    pub comment: Option<String>,
    pub attached_picture: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaChapter {
    pub title: Option<String>,
    pub start_position_ms: u64,
    pub end_position_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaSourceTechnicalDetails {
    pub duration_ms: Option<u64>,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub video_profile: Option<String>,
    pub video_level: Option<String>,
    pub video_bit_depth: Option<u32>,
    #[serde(default)]
    pub video_ref_frames: Option<u32>,
    #[serde(default)]
    pub video_is_interlaced: Option<bool>,
    #[serde(default)]
    pub video_rotation_degrees: Option<i32>,
    #[serde(default)]
    pub video_sample_aspect_ratio: Option<String>,
    #[serde(default)]
    pub video_display_aspect_ratio: Option<String>,
    #[serde(default)]
    pub video_is_anamorphic: Option<bool>,
    pub video_chroma_subsampling: Option<String>,
    pub video_color_range: Option<String>,
    pub video_color_range_type: Option<String>,
    pub video_color_space: Option<String>,
    pub video_color_transfer: Option<String>,
    pub video_color_primaries: Option<String>,
    #[serde(default)]
    pub video_dovi_profile: Option<u32>,
    #[serde(default)]
    pub video_dovi_level: Option<u32>,
    #[serde(default)]
    pub video_dovi_bl_signal_compatibility_id: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub bitrate_bps: Option<u64>,
    pub audio_tracks: Vec<MediaAudioTrack>,
    pub subtitle_tracks: Vec<MediaSubtitleTrack>,
    #[serde(default)]
    pub attachment_tracks: Vec<MediaAttachmentTrack>,
    #[serde(default)]
    pub chapters: Vec<MediaChapter>,
}

/// How sharp a picture is: 3 for 4K, 2 for 1080p, 1 for 720p, else 0. Widescreen films
/// lose lines and older ones lose columns, so either side can qualify.
pub fn resolution_tier(width: Option<u32>, height: Option<u32>) -> u8 {
    let (width, height) = (width.unwrap_or(0), height.unwrap_or(0));
    let (long, short) = (width.max(height), width.min(height));
    [(3800, 2000), (1900, 1000), (1200, 700)]
        .iter()
        .position(|(min_long, min_short)| long >= *min_long || short >= *min_short)
        .map_or(0, |index| 3 - index as u8)
}

/// The badge for a resolution: "4K", "1080p", "720p" or "SD".
pub fn resolution_label(width: Option<u32>, height: Option<u32>) -> &'static str {
    ["SD", "720p", "1080p", "4K"][usize::from(resolution_tier(width, height))]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaSourceSummary {
    pub id: MediaSourceId,
    pub library_root_id: LibraryId,
    pub owner_kind: Option<LibraryItemKind>,
    pub owner_id: Option<String>,
    pub path: String,
    pub relative_path: String,
    pub display_name: String,
    pub file_size_bytes: u64,
    pub modified_at_ms: u64,
    pub source_signature_scheme: String,
    pub source_signature_value: String,
    pub availability: MediaSourceAvailability,
    pub probe_status: MediaSourceProbeStatus,
    pub probe_error: Option<String>,
    pub technical_details: Option<MediaSourceTechnicalDetails>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngestCandidateSummary {
    pub id: IngestCandidateId,
    pub library_root_id: LibraryId,
    pub media_source: MediaSourceSummary,
    pub ingest_status: IngestStatus,
    pub metadata_status: MetadataStatus,
    pub discovered_at_ms: u64,
    pub updated_at_ms: u64,
    pub unavailable_at_ms: Option<u64>,
}
