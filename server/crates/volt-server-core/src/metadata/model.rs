use volt_model::identity::ids::IngestCandidateId;
use volt_model::library::MetadataEnrichmentState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataRefreshJob {
    pub media_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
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

impl MetadataResolutionReport {
    /// Adds the counts of a later batch.
    pub fn add(&mut self, later: &Self) {
        for (total, more) in [
            (&mut self.attempted_candidates, later.attempted_candidates),
            (&mut self.resolved_movies, later.resolved_movies),
            (&mut self.resolved_episodes, later.resolved_episodes),
            (&mut self.failed_candidates, later.failed_candidates),
            (&mut self.smg_enriched_movies, later.smg_enriched_movies),
            (&mut self.smg_enriched_episodes, later.smg_enriched_episodes),
            (&mut self.local_fallback_movies, later.local_fallback_movies),
            (&mut self.local_fallback_episodes, later.local_fallback_episodes),
            (&mut self.provider_misses, later.provider_misses),
            (&mut self.provider_ambiguities, later.provider_ambiguities),
            (&mut self.provider_errors, later.provider_errors),
            (&mut self.batch_search_requests_sent, later.batch_search_requests_sent),
            (&mut self.detail_hydrations_sent, later.detail_hydrations_sent),
        ] {
            *total = total.saturating_add(more);
        }
        self.last_candidate_id = later.last_candidate_id.or(self.last_candidate_id);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExternalRef {
    pub namespace: String,
    pub value: String,
}

/// A title in an outside database, such as `tmdb` 603 or `imdb` tt0133093.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TitleRef {
    pub namespace: String,
    pub value: String,
}

impl TitleRef {
    pub fn new(namespace: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            value: value.into(),
        }
    }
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
    /// The broadcast date (YYYY-MM-DD) of a daily show, whose files have no episode
    /// number. Until the episode is found, the season is the year and the number is MMDD.
    pub aired_on: Option<String>,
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

/// The match an admin chose. It is used on every refresh instead of searching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitlePin {
    /// Use the file's own details and never look the title up.
    FileDetails,
    Title(TitleRef),
}

/// A detail an admin edited, which refreshes must not overwrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LockedField {
    Title,
    SortTitle,
    Summary,
    Year,
    Genres,
    ExternalRefs,
    Poster,
    AiredOn,
    /// The season and episode number.
    Number,
}

impl LockedField {
    const ALL: [Self; 9] = [
        Self::Title,
        Self::SortTitle,
        Self::Summary,
        Self::Year,
        Self::Genres,
        Self::ExternalRefs,
        Self::Poster,
        Self::AiredOn,
        Self::Number,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::SortTitle => "sort_title",
            Self::Summary => "summary",
            Self::Year => "year",
            Self::Genres => "genres",
            Self::ExternalRefs => "external_refs",
            Self::Poster => "poster",
            Self::AiredOn => "aired_on",
            Self::Number => "number",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.as_str() == value)
    }
}

/// What an admin fixed about a title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleOverride {
    pub pin: Option<TitlePin>,
    pub locked: std::collections::BTreeSet<LockedField>,
}

/// What the library already knows about the title a file belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CandidateContext {
    /// The movie or series id, when the file already belongs to one, or when an
    /// admin fixed a title whose files are named like this one.
    pub title_id: Option<String>,
    /// The source that supplied the title's current details.
    pub provider: Option<String>,
    pub pin: Option<TitlePin>,
    /// Season and episode set by an admin.
    pub episode_number: Option<(u32, u32)>,
}

/// What a match is searched as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TitleKind {
    Movie,
    Series,
}

impl From<TitleKind> for volt_model::library::LibraryItemKind {
    fn from(kind: TitleKind) -> Self {
        match kind {
            TitleKind::Movie => Self::Movie,
            TitleKind::Series => Self::Series,
        }
    }
}

/// A title somebody asks for, with what is needed to recognise it later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantedTitle {
    pub details: TitleMatch,
    /// Its ids in every database the source knows, `details.reference` included.
    pub references: Vec<TitleRef>,
    pub certificate: Option<String>,
}

/// One search result an admin can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleMatch {
    pub reference: TitleRef,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub overview: Option<String>,
    /// The poster at the source, for the admin to compare.
    pub poster_url: Option<String>,
}
