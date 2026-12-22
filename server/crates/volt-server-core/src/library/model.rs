use anyhow::{Result, bail};
use serde::Serialize;
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_model::library::{
    IngestCandidateSummary, IngestStatus, LibraryItemKind, LibraryRootSummary,
    MediaSourceAvailability, MediaSourceProbeStatus, MetadataStatus,
};

pub type Episode = volt_model::library::EpisodeSummary;
pub type EpisodeDetail = volt_model::library::EpisodeDetail;
pub type IngestCandidate = volt_model::library::IngestCandidateSummary;
pub type LibraryRoot = volt_model::library::LibraryRootSummary;
pub type MediaSource = volt_model::library::MediaSourceSummary;
pub type Movie = volt_model::library::MovieSummary;
pub type MovieDetail = volt_model::library::MovieDetail;
pub type Season = volt_model::library::SeasonSummary;
pub type SeasonDetail = volt_model::library::SeasonDetail;
pub type Series = volt_model::library::SeriesSummary;
pub type SeriesDetail = volt_model::library::SeriesDetail;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryArtworkStatus {
    Missing,
    Available,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryArtworkSource {
    Uploaded,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryItemPrimaryArtwork {
    pub item_kind: LibraryItemKind,
    pub item_id: String,
    pub library_root_id: LibraryId,
    pub image_type: String,
    pub status: PrimaryArtworkStatus,
    pub source: Option<PrimaryArtworkSource>,
    pub url: Option<String>,
    pub content_type: Option<String>,
    pub content_length_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedMediaFile {
    pub absolute_path: String,
    pub relative_path: String,
    pub display_name: String,
    pub file_size_bytes: u64,
    pub modified_at_ms: u64,
    pub source_signature_scheme: String,
    pub source_signature_value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LibraryWalkProgress {
    pub directories_visited: u64,
    pub files_examined: u64,
    pub candidates_accepted: u64,
    pub items_ignored: u64,
    pub unreadable_directories: u64,
    pub depth_cap_hits: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LibraryWalkSummary {
    pub directories_visited: u64,
    pub files_examined: u64,
    pub candidates_accepted: u64,
    pub items_ignored: u64,
    pub unreadable_directories: u64,
    pub depth_cap_hits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryScanReport {
    pub root_id: LibraryId,
    pub discovered_sources: u32,
    pub moved_sources: u32,
    pub changed_sources: u32,
    pub unavailable_sources: u32,
    pub unchanged_sources: u32,
    pub pending_probe_sources: u32,
    pub ambiguous_move_fallbacks_attempted: u32,
    pub ambiguous_move_fallbacks_resolved: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaProbeReport {
    pub attempted_sources: u32,
    pub succeeded_sources: u32,
    pub failed_sources: u32,
    pub last_probed_source_id: Option<MediaSourceId>,
    /// Nothing could be read, and the files are still waiting.
    pub tool_missing: bool,
}

pub const DEFAULT_INGEST_CANDIDATES_PAGE_LIMIT: u32 = 100;
pub const MAX_INGEST_CANDIDATES_PAGE_LIMIT: u32 = 500;
pub const DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT: u32 = 50;
pub const MAX_LIBRARY_BROWSE_PAGE_LIMIT: u32 = 200;
pub const MAX_INGEST_CANDIDATE_SEARCH_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct IngestCandidateConnection {
    pub nodes: Vec<IngestCandidateSummary>,
    pub total_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IngestCandidateFilter {
    pub ingest_status: Option<IngestStatus>,
    pub metadata_status: Option<MetadataStatus>,
    pub probe_status: Option<MediaSourceProbeStatus>,
    pub availability: Option<MediaSourceAvailability>,
    pub search: Option<String>,
}

impl IngestCandidateFilter {
    pub fn validate(&self) -> Result<()> {
        let Some(search) = self.search.as_deref().map(str::trim) else {
            return Ok(());
        };
        if search.is_empty() {
            return Ok(());
        }
        if search.chars().count() > MAX_INGEST_CANDIDATE_SEARCH_LEN {
            bail!(
                "ingest candidate search must be at most {MAX_INGEST_CANDIDATE_SEARCH_LEN} characters"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestCandidatesPage {
    pub limit: u32,
    pub offset: u32,
}

impl IngestCandidatesPage {
    pub fn new(limit: u32, offset: u32) -> Result<Self> {
        if limit == 0 {
            bail!("limit must be positive");
        }
        if limit > MAX_INGEST_CANDIDATES_PAGE_LIMIT {
            bail!("limit must not exceed {MAX_INGEST_CANDIDATES_PAGE_LIMIT}");
        }
        Ok(Self { limit, offset })
    }
}

impl Default for IngestCandidatesPage {
    fn default() -> Self {
        Self {
            limit: DEFAULT_INGEST_CANDIDATES_PAGE_LIMIT,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IngestCounts {
    pub total: u32,
    pub discovered: u32,
    pub resolved: u32,
    pub unavailable: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MetadataCounts {
    pub pending: u32,
    pub complete: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeCounts {
    pub pending: u32,
    pub ready: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRootPipelineSummary {
    pub root: LibraryRootSummary,
    pub ingest_counts: IngestCounts,
    pub metadata_counts: MetadataCounts,
    pub probe_counts: ProbeCounts,
    pub seek_artifact_counts: crate::artifacts::model::SeekArtifactCounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBrowsePage {
    pub limit: u32,
    pub offset: u32,
}

impl LibraryBrowsePage {
    pub fn new(limit: u32, offset: u32) -> Result<Self> {
        if limit == 0 {
            bail!("limit must be positive");
        }
        if limit > MAX_LIBRARY_BROWSE_PAGE_LIMIT {
            bail!("limit must not exceed {MAX_LIBRARY_BROWSE_PAGE_LIMIT}");
        }
        Ok(Self { limit, offset })
    }
}

impl Default for LibraryBrowsePage {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT,
            offset: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{IngestCandidateFilter, MAX_INGEST_CANDIDATE_SEARCH_LEN};

    #[test]
    fn validates_ingest_candidate_search_length() {
        let filter = IngestCandidateFilter {
            search: Some("x".repeat(MAX_INGEST_CANDIDATE_SEARCH_LEN)),
            ..IngestCandidateFilter::default()
        };
        assert!(filter.validate().is_ok());

        let too_long = IngestCandidateFilter {
            search: Some("x".repeat(MAX_INGEST_CANDIDATE_SEARCH_LEN + 1)),
            ..IngestCandidateFilter::default()
        };
        assert!(too_long.validate().is_err());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieConnection {
    pub nodes: Vec<Movie>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesConnection {
    pub nodes: Vec<Series>,
    pub total_count: u64,
}
