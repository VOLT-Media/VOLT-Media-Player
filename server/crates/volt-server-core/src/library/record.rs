use volt_model::identity::ids::{
    EpisodeId, IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeasonId, SeriesId,
};
use volt_model::library::{
    IngestStatus, LibraryItemKind, MediaSourceAvailability, MediaSourceProbeStatus,
    MetadataEnrichmentState, MetadataStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRootRecord {
    pub id: LibraryId,
    pub name: String,
    pub path: String,
    pub collection_type: Option<String>,
    pub enabled: bool,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSourceRecord {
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
    pub file_signature: String,
    pub availability: MediaSourceAvailability,
    pub probe_status: MediaSourceProbeStatus,
    pub probe_error: Option<String>,
    pub technical_details_json: Option<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub last_seen_at_ms: u64,
    pub unavailable_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieRecord {
    pub id: MovieId,
    pub library_root_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    /// Exact upload date (YYYY-MM-DD), known for downloaded videos.
    pub release_date: Option<String>,
    pub poster_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub studio: Option<String>,
    pub language: Option<String>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesRecord {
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
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonRecord {
    pub id: SeasonId,
    pub series_id: SeriesId,
    pub season_number: u32,
    pub title: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeRecord {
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
    pub metadata_enrichment_state: Option<MetadataEnrichmentState>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<u64>,
    pub metadata_complete: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataExternalRefRecord {
    pub owner_kind: LibraryItemKind,
    pub owner_id: String,
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestCandidateRecord {
    pub id: IngestCandidateId,
    pub library_root_id: LibraryId,
    pub media_source_id: MediaSourceId,
    pub ingest_status: IngestStatus,
    pub metadata_status: MetadataStatus,
    pub discovered_at_ms: u64,
    pub updated_at_ms: u64,
    pub unavailable_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestCandidateWithSourceRecord {
    pub candidate: IngestCandidateRecord,
    pub source: MediaSourceRecord,
}
