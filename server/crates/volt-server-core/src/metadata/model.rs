use volt_model::identity::ids::IngestCandidateId;
use volt_model::library::MetadataEnrichmentState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataRefreshJob {
    pub media_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MetadataResolutionReport {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExternalRef {
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMovieMetadata {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub studio: Option<String>,
    pub genres: Vec<String>,
    pub language: Option<String>,
    pub external_refs: Vec<ResolvedExternalRef>,
    pub enrichment_state: MetadataEnrichmentState,
    pub provider: Option<String>,
    pub enriched_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSeriesMetadata {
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
    pub external_refs: Vec<ResolvedExternalRef>,
    pub enrichment_state: MetadataEnrichmentState,
    pub provider: Option<String>,
    pub enriched_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEpisodeMetadata {
    pub series: ResolvedSeriesMetadata,
    pub season_number: u32,
    pub episode_number: u32,
    pub absolute_number: Option<u32>,
    pub title: String,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub aired_on: Option<String>,
    pub is_filler: bool,
    pub is_recap: bool,
    pub external_refs: Vec<ResolvedExternalRef>,
    pub enrichment_state: MetadataEnrichmentState,
    pub provider: Option<String>,
    pub enriched_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieSeed {
    pub title: String,
    pub release_year: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeSeed {
    pub series_title: String,
    pub season_number: u32,
    pub episode_number: u32,
    pub episode_title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataSeed {
    Movie(MovieSeed),
    Episode(EpisodeSeed),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrichmentOutcome<T> {
    Enriched(T),
    NoMatch,
    Ambiguous,
    ProviderError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedMetadata {
    Movie(ResolvedMovieMetadata),
    Episode(ResolvedEpisodeMetadata),
}
