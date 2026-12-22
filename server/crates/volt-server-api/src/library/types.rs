use async_graphql::{ComplexObject, Context, Enum, InputObject, Result, SimpleObject};

use crate::artifacts::types::SeekArtifactCountsType;
use crate::artwork::types::PrimaryArtworkType;
use crate::audit::types::ConnectionPageInput;
use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::personalization::types::PersonalizedItemKindType;
use volt_model::player::{PlayerLibraryIndexEntry, PlayerSavedTitle, PlayerUserItemKind};
use volt_server_core::library::jobs::scan_root_job_id;
use volt_server_core::library::model::{
    IngestCandidateFilter, IngestCandidatesPage, IngestCounts, LibraryBrowsePage,
    LibraryRootPipelineSummary, MetadataCounts, ProbeCounts,
};

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct LibraryRootType {
    pub id: String,
    pub name: String,
    #[graphql(skip)]
    pub path: String,
    pub collection_type: Option<String>,
    pub enabled: bool,
    pub scan_job_id: String,
}

pub(crate) fn may_see_file_locations(ctx: &Context<'_>) -> bool {
    app_context(ctx)
        .app
        .may_see_file_locations(request_actor(ctx))
}

#[ComplexObject]
impl LibraryRootType {
    /// The library's folder on the server. Empty for people who do not manage libraries.
    async fn path(&self, ctx: &Context<'_>) -> &str {
        if may_see_file_locations(ctx) {
            &self.path
        } else {
            ""
        }
    }

    async fn paths(&self, ctx: &Context<'_>) -> Result<Vec<String>> {
        let id = crate::library::external_videos::root_id(&self.id)?;
        app_context(ctx)
            .app
            .managed_library_root_paths(request_actor(ctx), id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }
}

#[derive(InputObject)]
pub struct ConfigureLibraryRootInput {
    pub id: Option<String>,
    pub name: String,
    pub paths: Vec<String>,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum LibraryEventKindType {
    RootAdded,
    RootRemoved,
    RootRenamed,
    RootPathUpdated,
    RootCollectionTypeUpdated,
    RootEnabledUpdated,
    RootScanned,
    SourcesProbed,
    MetadataResolved,
    SubtitleArtifactsDerived,
    SubtitleArtifactUploaded,
    SubtitleArtifactDeleted,
    SeekArtifactsDerived,
    TrickplayArtifactsDerived,
    MovieMetadataUpdated,
    SeriesMetadataUpdated,
    SeasonMetadataUpdated,
    EpisodeMetadataUpdated,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryRootScanEventType {
    pub root_id: String,
    pub discovered_sources: u32,
    pub moved_sources: u32,
    pub changed_sources: u32,
    pub unavailable_sources: u32,
    pub unchanged_sources: u32,
    pub pending_probe_sources: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibrarySourcesProbeEventType {
    pub attempted_sources: u32,
    pub succeeded_sources: u32,
    pub failed_sources: u32,
    pub last_probed_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryMetadataResolutionEventType {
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
    pub last_candidate_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibrarySubtitleArtifactDeriveEventType {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibrarySubtitleArtifactDeletedEventType {
    pub item_id: String,
    pub library_root_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibrarySubtitleArtifactUploadedEventType {
    pub item_id: String,
    pub library_root_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryMediaSourceArtifactDeriveEventType {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryMetadataEventType {
    pub item_kind: LibraryItemKindType,
    pub item_id: String,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub year: Option<u16>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub aired_on: Option<String>,
    pub first_aired_on: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub metadata_complete: Option<bool>,
    pub external_refs: Vec<MetadataExternalRefType>,
    pub genres: Option<Vec<String>>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: LibraryEventKindType,
    pub root_id: Option<String>,
    pub root: Option<LibraryRootType>,
    pub previous_name: Option<String>,
    pub previous_path: Option<String>,
    pub previous_collection_type: Option<String>,
    pub previous_enabled: Option<bool>,
    pub scan: Option<LibraryRootScanEventType>,
    pub sources_probe: Option<LibrarySourcesProbeEventType>,
    pub metadata_resolution: Option<LibraryMetadataResolutionEventType>,
    pub subtitle_artifacts: Option<LibrarySubtitleArtifactDeriveEventType>,
    pub subtitle_artifact_uploaded: Option<LibrarySubtitleArtifactUploadedEventType>,
    pub subtitle_artifact_deleted: Option<LibrarySubtitleArtifactDeletedEventType>,
    pub seek_artifacts: Option<LibraryMediaSourceArtifactDeriveEventType>,
    pub trickplay_artifacts: Option<LibraryMediaSourceArtifactDeriveEventType>,
    pub metadata: Option<LibraryMetadataEventType>,
}

#[derive(Debug, Clone, Default, InputObject)]
pub struct LibraryEventFilterInput {
    pub root_id: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct LibraryEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<LibraryEventFilterInput>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct IngestCandidateType {
    pub id: String,
    pub library_root_id: String,
    pub ingest_status: IngestStatusType,
    pub metadata_status: MetadataStatusType,
    pub discovered_at_ms: Long,
    pub updated_at_ms: Long,
    pub unavailable_at_ms: Option<Long>,
    pub media_source: MediaSourceType,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct IngestCandidateConnectionType {
    pub nodes: Vec<IngestCandidateType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct IngestCountsType {
    pub total: u32,
    pub discovered: u32,
    pub resolved: u32,
    pub unavailable: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MetadataCountsType {
    pub pending: u32,
    pub complete: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ProbeCountsType {
    pub pending: u32,
    pub ready: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryRootPipelineSummaryType {
    pub root: LibraryRootType,
    pub ingest_counts: IngestCountsType,
    pub metadata_counts: MetadataCountsType,
    pub probe_counts: ProbeCountsType,
    pub seek_artifact_counts: SeekArtifactCountsType,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MovieSummaryType {
    pub id: String,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub metadata_complete: bool,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MovieConnectionType {
    pub nodes: Vec<MovieSummaryType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MovieDetailType {
    pub id: String,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub studio: Option<String>,
    pub language: Option<String>,
    pub external_refs: Vec<MetadataExternalRefType>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentStateType>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<Long>,
    pub metadata_complete: bool,
    pub media_sources: Vec<MediaSourceType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeriesSummaryType {
    pub id: String,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub metadata_complete: bool,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeriesConnectionType {
    pub nodes: Vec<SeriesSummaryType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlayerLibraryKindType {
    Movies,
    Series,
    Mixed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlayerTitleKindType {
    Movie,
    Series,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerLibraryType {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub kind: PlayerLibraryKindType,
    pub is_music: bool,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerUserItemDataType {
    pub item_ref: String,
    pub item_kind: PersonalizedItemKindType,
    pub item_id: String,
    pub is_favorite: bool,
    pub personal_rating: Option<f64>,
    pub played: bool,
    pub play_count: u32,
    pub last_played_at_ms: Option<Long>,
    pub updated_at_ms: Long,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerTitleCardType {
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKindType,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub playable_ref: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<crate::playback::types::PlaybackBookmarkType>,
    pub resume_entry: Option<ContinueWatchingEntryType>,
    pub next_up_entry: Option<PlayerNextUpEntryType>,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// Exact upload date (YYYY-MM-DD) for downloaded videos.
    pub release_date: Option<String>,
    pub user_data: Option<PlayerUserItemDataType>,
}

#[ComplexObject]
impl PlayerTitleCardType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_item_ref(actor, &self.title_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct ContinueWatchingEntryType {
    pub playable_ref: String,
    pub item_kind: crate::playback::types::PlaybackItemKindType,
    pub item_id: String,
    pub library_id: String,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub user_data: Option<PlayerUserItemDataType>,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: Long,
    pub resumable: bool,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerNextUpEntryType {
    pub playable_ref: String,
    pub item_kind: crate::playback::types::PlaybackItemKindType,
    pub item_id: String,
    pub library_id: String,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub user_data: Option<PlayerUserItemDataType>,
    pub runtime_ms: Option<u64>,
}

#[ComplexObject]
impl ContinueWatchingEntryType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_playable(actor, &self.playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[ComplexObject]
impl PlayerNextUpEntryType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_playable(actor, &self.playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerRecentRailType {
    pub library: PlayerLibraryType,
    pub items: Vec<PlayerTitleCardType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerHomeType {
    pub libraries: Vec<PlayerLibraryType>,
    pub continue_watching: Vec<ContinueWatchingEntryType>,
    pub next_up: Vec<PlayerNextUpEntryType>,
    pub recent_rails: Vec<PlayerRecentRailType>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerLibraryPageType {
    pub library: PlayerLibraryType,
    pub items: Vec<PlayerTitleCardType>,
    pub total_count: u64,
}

#[async_graphql::ComplexObject]
impl PlayerLibraryPageType {
    async fn external_videos(
        &self,
        ctx: &Context<'_>,
    ) -> Result<Vec<crate::library::external_videos::ExternalVideoType>> {
        crate::library::external_videos::list(ctx, &self.library.id)
    }
}

/// The most titles one collection or playlist returns at once.
const MAX_SAVED_TITLES: u32 = 1_000;

/// One saved movie, show or episode of a collection or playlist.
#[derive(Debug, Clone, SimpleObject)]
pub struct SavedTitleType {
    /// The reference as it was saved, matching the list's `itemIds`.
    pub item_id: String,
    pub kind: PersonalizedItemKindType,
    pub title: String,
    pub episode_title: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub playable_ref: Option<String>,
}

impl SavedTitleType {
    pub(crate) fn load(
        ctx: &Context<'_>,
        item_ids: &[String],
        limit: Option<u32>,
    ) -> Result<Vec<Self>> {
        let limit = limit.unwrap_or(MAX_SAVED_TITLES).min(MAX_SAVED_TITLES) as usize;
        let titles = app_context(ctx)
            .app
            .player_saved_titles(request_actor(ctx), item_ids, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(titles.into_iter().map(Into::into).collect())
    }
}

impl From<PlayerSavedTitle> for SavedTitleType {
    fn from(value: PlayerSavedTitle) -> Self {
        Self {
            item_id: value.item_id,
            kind: match value.kind {
                PlayerUserItemKind::Movie => PersonalizedItemKindType::Movie,
                PlayerUserItemKind::Series => PersonalizedItemKindType::Series,
                PlayerUserItemKind::Episode => PersonalizedItemKindType::Episode,
            },
            title: value.title,
            episode_title: value.episode_title,
            subtitle: value.subtitle,
            poster_url: value.poster_url,
            library_slug: value.library_slug,
            title_slug: value.title_slug,
            season_slug: value.season_slug,
            playable_ref: value.playable_ref,
        }
    }
}

/// What sorting and filtering a library needs to know about one of its titles.
#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerLibraryIndexEntryType {
    pub title_ref: String,
    pub title: String,
    pub sort_title: Option<String>,
    /// The release year, or the channel of a downloaded video.
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub year: Option<u16>,
    /// Exact upload date (YYYY-MM-DD) for downloaded videos.
    pub release_date: Option<String>,
    pub added_at_ms: Long,
    /// The critics' and viewers' score out of 10.
    pub rating: Option<f64>,
    /// A show's is the length of one episode.
    pub runtime_ms: Option<u64>,
    /// The best version there is: `4K`, `1080p`, `720p` or `SD`.
    pub resolution: Option<String>,
    pub genres: Vec<String>,
    pub played: bool,
}

impl From<PlayerLibraryIndexEntry> for PlayerLibraryIndexEntryType {
    fn from(value: PlayerLibraryIndexEntry) -> Self {
        Self {
            title_ref: value.title_ref,
            title: value.title,
            sort_title: value.sort_title,
            subtitle: value.subtitle,
            poster_url: value.poster_url,
            year: value.year,
            release_date: value.release_date,
            added_at_ms: Long(value.added_at_ms),
            rating: value.rating,
            runtime_ms: value.runtime_ms,
            resolution: value.resolution,
            genres: value.genres,
            played: value.played,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerSearchLibraryResultsType {
    pub library: PlayerLibraryType,
    pub items: Vec<PlayerTitleCardType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerSearchResultsType {
    pub query: String,
    pub libraries: Vec<PlayerSearchLibraryResultsType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerSeasonSummaryType {
    pub season_id: String,
    pub season_slug: String,
    pub season_number: u32,
    pub title: String,
    pub episode_count: u32,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerTitleDetailType {
    pub media_features: Vec<String>,
    pub metadata: async_graphql::Json<serde_json::Value>,
    pub library: PlayerLibraryType,
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKindType,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub user_data: Option<PlayerUserItemDataType>,
    pub runtime_ms: Option<u64>,
    pub metadata_complete: bool,
    pub playable_ref: Option<String>,
    pub bookmark: Option<crate::playback::types::PlaybackBookmarkType>,
    pub resume_entry: Option<ContinueWatchingEntryType>,
    pub next_up_entry: Option<PlayerNextUpEntryType>,
    pub seasons: Vec<PlayerSeasonSummaryType>,
}

#[ComplexObject]
impl PlayerTitleDetailType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_item_ref(actor, &self.title_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerEpisodeEntryType {
    pub image_url: Option<String>,
    pub episode_id: String,
    pub playable_ref: String,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<crate::playback::types::PlaybackBookmarkType>,
    pub user_data: Option<PlayerUserItemDataType>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerSeasonDetailType {
    pub library: PlayerLibraryType,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub season_id: String,
    pub season_slug: String,
    pub season_number: u32,
    pub season_title: String,
    pub resume_entry: Option<ContinueWatchingEntryType>,
    pub next_up_entry: Option<PlayerNextUpEntryType>,
    pub episodes: Vec<PlayerEpisodeEntryType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerChapterType {
    pub title: Option<String>,
    pub start_position_ms: u64,
    pub end_position_ms: Option<u64>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlayerAdjacentPlayableType {
    pub playable_ref: String,
    pub item_kind: crate::playback::types::PlaybackItemKindType,
    pub item_id: String,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayerPlayableType {
    pub playable_ref: String,
    pub item_kind: crate::playback::types::PlaybackItemKindType,
    pub item_id: String,
    pub media_id: String,
    pub library: PlayerLibraryType,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub display_title: String,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub user_data: Option<PlayerUserItemDataType>,
    pub bookmark: Option<crate::playback::types::PlaybackBookmarkType>,
    pub runtime_ms: Option<u64>,
    pub chapters: Vec<PlayerChapterType>,
    pub next_up_entry: Option<PlayerNextUpEntryType>,
    pub previous_playable: Option<PlayerAdjacentPlayableType>,
    pub next_playable: Option<PlayerAdjacentPlayableType>,
    pub previous_playable_ref: Option<String>,
    pub next_playable_ref: Option<String>,
}

#[ComplexObject]
impl PlayerPlayableType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_playable(actor, &self.playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[ComplexObject]
impl PlayerEpisodeEntryType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_playable(actor, &self.playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[ComplexObject]
impl PlayerSeasonDetailType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_item_ref(actor, &self.title_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeriesDetailType {
    pub id: String,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    pub first_aired_on: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub runtime_ms: Option<u64>,
    pub status: Option<String>,
    pub network: Option<String>,
    pub country: Option<String>,
    pub language: Option<String>,
    pub external_refs: Vec<MetadataExternalRefType>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentStateType>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<Long>,
    pub metadata_complete: bool,
    pub seasons: Vec<SeasonDetailType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SeasonDetailType {
    pub id: String,
    pub series_id: String,
    pub season_number: u32,
    pub title: String,
    pub episodes: Vec<EpisodeDetailType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct EpisodeDetailType {
    pub id: String,
    pub series_id: String,
    pub season_id: String,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub aired_on: Option<String>,
    pub absolute_number: Option<u32>,
    pub is_filler: bool,
    pub is_recap: bool,
    pub external_refs: Vec<MetadataExternalRefType>,
    pub metadata_enrichment_state: Option<MetadataEnrichmentStateType>,
    pub metadata_provider: Option<String>,
    pub metadata_enriched_at_ms: Option<Long>,
    pub metadata_complete: bool,
    pub media_sources: Vec<MediaSourceType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MetadataExternalRefType {
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum MetadataEnrichmentStateType {
    LocalFallback,
    SmgEnriched,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct MediaSourceType {
    pub id: String,
    pub library_root_id: String,
    pub owner_kind: Option<LibraryItemKindType>,
    pub owner_id: Option<String>,
    #[graphql(skip)]
    pub path: String,
    #[graphql(skip)]
    pub relative_path: String,
    pub display_name: String,
    #[graphql(skip)]
    pub file_size_bytes: Long,
    pub modified_at_ms: Long,
    pub source_signature_scheme: String,
    #[graphql(skip)]
    pub source_signature_value: String,
    pub availability: MediaSourceAvailabilityType,
    pub probe_status: MediaSourceProbeStatusType,
    #[graphql(skip)]
    pub probe_error: Option<String>,
    pub technical_details: Option<MediaSourceTechnicalDetailsType>,
}

/// Details of the file on the server. People who do not manage libraries get empty values,
/// so that every app keeps the fields it asks for.
#[ComplexObject]
impl MediaSourceType {
    async fn path(&self, ctx: &Context<'_>) -> &str {
        if may_see_file_locations(ctx) { &self.path } else { "" }
    }

    async fn relative_path(&self, ctx: &Context<'_>) -> &str {
        if may_see_file_locations(ctx) { &self.relative_path } else { "" }
    }

    async fn file_size_bytes(&self, ctx: &Context<'_>) -> Long {
        if may_see_file_locations(ctx) { self.file_size_bytes } else { Long(0) }
    }

    async fn source_signature_value(&self, ctx: &Context<'_>) -> &str {
        if may_see_file_locations(ctx) { &self.source_signature_value } else { "" }
    }

    async fn probe_error(&self, ctx: &Context<'_>) -> Option<&str> {
        self.probe_error
            .as_deref()
            .filter(|_| may_see_file_locations(ctx))
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MediaSourceTechnicalDetailsType {
    pub duration_ms: Option<u64>,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub video_profile: Option<String>,
    pub video_level: Option<String>,
    pub video_bit_depth: Option<u32>,
    pub video_ref_frames: Option<u32>,
    pub video_is_interlaced: Option<bool>,
    pub video_rotation_degrees: Option<i32>,
    pub video_sample_aspect_ratio: Option<String>,
    pub video_display_aspect_ratio: Option<String>,
    pub video_is_anamorphic: Option<bool>,
    pub video_chroma_subsampling: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub bitrate_bps: Option<Long>,
    pub audio_tracks: Vec<MediaAudioTrackType>,
    pub subtitle_tracks: Vec<MediaSubtitleTrackType>,
    pub attachment_tracks: Vec<MediaAttachmentTrackType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MediaAttachmentTrackType {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub codec_tag: Option<String>,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
    pub comment: Option<String>,
    pub attached_picture: bool,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MediaAudioTrackType {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub channels: Option<u32>,
    pub bitrate_bps: Option<Long>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub channel_layout: Option<String>,
    pub is_default: bool,
    pub title: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MediaSubtitleTrackType {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub title: Option<String>,
    pub delivery_kind: SubtitleDeliveryKindType,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum LibraryItemKindType {
    Movie,
    Series,
    Season,
    Episode,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum IngestStatusType {
    Discovered,
    Resolved,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum MetadataStatusType {
    Pending,
    Complete,
    Failed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum MediaSourceProbeStatusType {
    Pending,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum MediaSourceAvailabilityType {
    Available,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum SubtitleDeliveryKindType {
    EmbeddedText,
    EmbeddedImage,
    ExternalText,
    ExternalImage,
}

#[derive(Debug, Clone, InputObject)]
pub struct AddLibraryRootInput {
    pub name: String,
    pub path: String,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct RemoveLibraryRootInput {
    pub name: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct RenameLibraryRootInput {
    pub name: String,
    pub new_name: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateLibraryRootPathInput {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateLibraryRootCollectionTypeInput {
    pub root_id: String,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateLibraryRootEnabledInput {
    pub root_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct MetadataExternalRefInput {
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateMovieMetadataInput {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub genres: Option<Vec<String>>,
    pub external_refs: Vec<MetadataExternalRefInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateSeriesMetadataInput {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub first_aired_on: Option<String>,
    pub image_url: Option<String>,
    pub external_refs: Vec<MetadataExternalRefInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateSeasonMetadataInput {
    pub title: Option<String>,
    pub season_number: Option<u32>,
    pub external_refs: Vec<MetadataExternalRefInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateEpisodeMetadataInput {
    pub title: String,
    pub summary: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub aired_on: Option<String>,
    pub external_refs: Vec<MetadataExternalRefInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct LibraryIngestCandidateFilterInput {
    pub ingest_status: Option<IngestStatusType>,
    pub metadata_status: Option<MetadataStatusType>,
    pub probe_status: Option<MediaSourceProbeStatusType>,
    pub availability: Option<MediaSourceAvailabilityType>,
    pub search: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryScanReportType {
    pub root_id: String,
    pub discovered_sources: u32,
    pub moved_sources: u32,
    pub changed_sources: u32,
    pub unavailable_sources: u32,
    pub unchanged_sources: u32,
    pub pending_probe_sources: u32,
    pub ambiguous_move_fallbacks_attempted: u32,
    pub ambiguous_move_fallbacks_resolved: u32,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MediaProbeReportType {
    pub attempted_sources: u32,
    pub succeeded_sources: u32,
    pub failed_sources: u32,
    pub last_probed_source_id: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct MetadataResolutionReportType {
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
    pub last_candidate_id: Option<String>,
}

impl From<volt_model::library::LibraryRootSummary> for LibraryRootType {
    fn from(value: volt_model::library::LibraryRootSummary) -> Self {
        Self {
            id: value.id.0.to_string(),
            name: value.name,
            path: value.path,
            collection_type: value.collection_type,
            enabled: value.enabled,
            scan_job_id: scan_root_job_id(value.id),
        }
    }
}

impl From<volt_server_core::library::model::LibraryScanReport> for LibraryScanReportType {
    fn from(value: volt_server_core::library::model::LibraryScanReport) -> Self {
        Self {
            root_id: value.root_id.to_string(),
            discovered_sources: value.discovered_sources,
            moved_sources: value.moved_sources,
            changed_sources: value.changed_sources,
            unavailable_sources: value.unavailable_sources,
            unchanged_sources: value.unchanged_sources,
            pending_probe_sources: value.pending_probe_sources,
            ambiguous_move_fallbacks_attempted: value.ambiguous_move_fallbacks_attempted,
            ambiguous_move_fallbacks_resolved: value.ambiguous_move_fallbacks_resolved,
        }
    }
}

impl From<volt_server_core::library::model::MediaProbeReport> for MediaProbeReportType {
    fn from(value: volt_server_core::library::model::MediaProbeReport) -> Self {
        Self {
            attempted_sources: value.attempted_sources,
            succeeded_sources: value.succeeded_sources,
            failed_sources: value.failed_sources,
            last_probed_source_id: value.last_probed_source_id.map(|id| id.to_string()),
        }
    }
}

impl From<volt_server_core::metadata::model::MetadataResolutionReport>
    for MetadataResolutionReportType
{
    fn from(value: volt_server_core::metadata::model::MetadataResolutionReport) -> Self {
        Self {
            attempted_candidates: value.attempted_candidates,
            resolved_movies: value.resolved_movies,
            resolved_episodes: value.resolved_episodes,
            failed_candidates: value.failed_candidates,
            smg_enriched_movies: value.smg_enriched_movies,
            smg_enriched_episodes: value.smg_enriched_episodes,
            local_fallback_movies: value.local_fallback_movies,
            local_fallback_episodes: value.local_fallback_episodes,
            provider_misses: value.provider_misses,
            provider_ambiguities: value.provider_ambiguities,
            provider_errors: value.provider_errors,
            batch_search_requests_sent: value.batch_search_requests_sent,
            detail_hydrations_sent: value.detail_hydrations_sent,
            last_candidate_id: value.last_candidate_id.map(|id| id.to_string()),
        }
    }
}

impl From<volt_model::library::IngestCandidateSummary> for IngestCandidateType {
    fn from(value: volt_model::library::IngestCandidateSummary) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            ingest_status: value.ingest_status.into(),
            metadata_status: value.metadata_status.into(),
            discovered_at_ms: Long(value.discovered_at_ms),
            updated_at_ms: Long(value.updated_at_ms),
            unavailable_at_ms: value.unavailable_at_ms.map(Long),
            media_source: value.media_source.into(),
        }
    }
}

impl From<volt_server_core::library::model::IngestCandidateConnection>
    for IngestCandidateConnectionType
{
    fn from(value: volt_server_core::library::model::IngestCandidateConnection) -> Self {
        Self {
            nodes: value.nodes.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<IngestCounts> for IngestCountsType {
    fn from(value: IngestCounts) -> Self {
        Self {
            total: value.total,
            discovered: value.discovered,
            resolved: value.resolved,
            unavailable: value.unavailable,
        }
    }
}

impl From<MetadataCounts> for MetadataCountsType {
    fn from(value: MetadataCounts) -> Self {
        Self {
            pending: value.pending,
            complete: value.complete,
            failed: value.failed,
        }
    }
}

impl From<ProbeCounts> for ProbeCountsType {
    fn from(value: ProbeCounts) -> Self {
        Self {
            pending: value.pending,
            ready: value.ready,
            failed: value.failed,
        }
    }
}

impl From<LibraryRootPipelineSummary> for LibraryRootPipelineSummaryType {
    fn from(value: LibraryRootPipelineSummary) -> Self {
        Self {
            root: value.root.into(),
            ingest_counts: value.ingest_counts.into(),
            metadata_counts: value.metadata_counts.into(),
            probe_counts: value.probe_counts.into(),
            seek_artifact_counts: value.seek_artifact_counts.into(),
        }
    }
}

impl From<volt_model::library::MovieSummary> for MovieSummaryType {
    fn from(value: volt_model::library::MovieSummary) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            title: value.title,
            sort_title: value.sort_title,
            release_year: value.release_year,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            metadata_complete: value.metadata_complete,
        }
    }
}

impl From<volt_server_core::library::model::MovieConnection> for MovieConnectionType {
    fn from(value: volt_server_core::library::model::MovieConnection) -> Self {
        Self {
            nodes: value.nodes.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<volt_model::library::MovieDetail> for MovieDetailType {
    fn from(value: volt_model::library::MovieDetail) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            title: value.title,
            sort_title: value.sort_title,
            summary: value.summary,
            release_year: value.release_year,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            runtime_ms: value.runtime_ms,
            status: value.status,
            studio: value.studio,
            language: value.language,
            external_refs: value.external_refs.into_iter().map(Into::into).collect(),
            metadata_enrichment_state: value.metadata_enrichment_state.map(Into::into),
            metadata_provider: value.metadata_provider,
            metadata_enriched_at_ms: value.metadata_enriched_at_ms.map(Long),
            metadata_complete: value.metadata_complete,
            media_sources: value.media_sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::library::SeriesSummary> for SeriesSummaryType {
    fn from(value: volt_model::library::SeriesSummary) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            title: value.title,
            sort_title: value.sort_title,
            year: value.year,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            metadata_complete: value.metadata_complete,
        }
    }
}

impl From<volt_server_core::library::model::SeriesConnection> for SeriesConnectionType {
    fn from(value: volt_server_core::library::model::SeriesConnection) -> Self {
        Self {
            nodes: value.nodes.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<volt_model::player::PlayerLibraryKind> for PlayerLibraryKindType {
    fn from(value: volt_model::player::PlayerLibraryKind) -> Self {
        match value {
            volt_model::player::PlayerLibraryKind::Movies => Self::Movies,
            volt_model::player::PlayerLibraryKind::Series => Self::Series,
            volt_model::player::PlayerLibraryKind::Mixed => Self::Mixed,
        }
    }
}

impl From<volt_model::player::PlayerTitleKind> for PlayerTitleKindType {
    fn from(value: volt_model::player::PlayerTitleKind) -> Self {
        match value {
            volt_model::player::PlayerTitleKind::Movie => Self::Movie,
            volt_model::player::PlayerTitleKind::Series => Self::Series,
        }
    }
}

impl From<volt_model::player::PlayerLibrary> for PlayerLibraryType {
    fn from(value: volt_model::player::PlayerLibrary) -> Self {
        Self {
            id: value.id.to_string(),
            name: value.name,
            slug: value.slug,
            kind: value.kind.into(),
            is_music: value.is_music,
            collection_type: value.collection_type,
        }
    }
}

impl From<volt_model::player::PlayerUserItemKind> for PersonalizedItemKindType {
    fn from(value: volt_model::player::PlayerUserItemKind) -> Self {
        match value {
            volt_model::player::PlayerUserItemKind::Movie => Self::Movie,
            volt_model::player::PlayerUserItemKind::Series => Self::Series,
            volt_model::player::PlayerUserItemKind::Episode => Self::Episode,
        }
    }
}

impl From<volt_model::player::PlayerUserItemData> for PlayerUserItemDataType {
    fn from(value: volt_model::player::PlayerUserItemData) -> Self {
        Self {
            item_ref: value.item_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            is_favorite: value.is_favorite,
            personal_rating: value.personal_rating,
            played: value.played,
            play_count: value.play_count,
            last_played_at_ms: value.last_played_at_ms.map(Long),
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

impl From<volt_model::player::PlayerTitleCard> for PlayerTitleCardType {
    fn from(value: volt_model::player::PlayerTitleCard) -> Self {
        Self {
            title_ref: value.title_ref,
            title_id: value.title_id,
            kind: value.kind.into(),
            title: value.title,
            sort_title: value.sort_title,
            title_slug: value.title_slug,
            playable_ref: value.playable_ref,
            runtime_ms: value.runtime_ms,
            bookmark: value.bookmark.map(Into::into),
            resume_entry: value.resume_entry.map(Into::into),
            next_up_entry: value.next_up_entry.map(Into::into),
            summary: value.summary,
            subtitle: value.subtitle,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            release_date: value.release_date,
            user_data: value.user_data.map(Into::into),
        }
    }
}

impl From<volt_model::player::ContinueWatchingEntry> for ContinueWatchingEntryType {
    fn from(value: volt_model::player::ContinueWatchingEntry) -> Self {
        Self {
            playable_ref: value.playable_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            library_id: value.library_id.to_string(),
            library_slug: value.library_slug,
            title_slug: value.title_slug,
            season_slug: value.season_slug,
            title: value.title,
            playable_title: value.playable_title,
            subtitle: value.subtitle,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            user_data: value.user_data.map(Into::into),
            position_ms: value.position_ms,
            runtime_ms: value.runtime_ms,
            updated_at_ms: Long(value.updated_at_ms),
            resumable: value.resumable,
        }
    }
}

impl From<volt_model::player::PlayerRecentRail> for PlayerRecentRailType {
    fn from(value: volt_model::player::PlayerRecentRail) -> Self {
        Self {
            library: value.library.into(),
            items: value.items.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::player::PlayerHome> for PlayerHomeType {
    fn from(value: volt_model::player::PlayerHome) -> Self {
        Self {
            libraries: value.libraries.into_iter().map(Into::into).collect(),
            continue_watching: value
                .continue_watching
                .into_iter()
                .map(Into::into)
                .collect(),
            next_up: value.next_up.into_iter().map(Into::into).collect(),
            recent_rails: value.recent_rails.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::player::PlayerNextUpEntry> for PlayerNextUpEntryType {
    fn from(value: volt_model::player::PlayerNextUpEntry) -> Self {
        Self {
            playable_ref: value.playable_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            library_id: value.library_id.to_string(),
            library_slug: value.library_slug,
            title_slug: value.title_slug,
            season_slug: value.season_slug,
            title: value.title,
            playable_title: value.playable_title,
            subtitle: value.subtitle,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            user_data: value.user_data.map(Into::into),
            runtime_ms: value.runtime_ms,
        }
    }
}

impl From<volt_model::player::PlayerLibraryPage> for PlayerLibraryPageType {
    fn from(value: volt_model::player::PlayerLibraryPage) -> Self {
        Self {
            library: value.library.into(),
            items: value.items.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<volt_model::player::PlayerSearchLibraryResults> for PlayerSearchLibraryResultsType {
    fn from(value: volt_model::player::PlayerSearchLibraryResults) -> Self {
        Self {
            library: value.library.into(),
            items: value.items.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<volt_model::player::PlayerSearchResults> for PlayerSearchResultsType {
    fn from(value: volt_model::player::PlayerSearchResults) -> Self {
        Self {
            query: value.query,
            libraries: value.libraries.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

impl From<volt_model::player::PlayerSeasonSummary> for PlayerSeasonSummaryType {
    fn from(value: volt_model::player::PlayerSeasonSummary) -> Self {
        Self {
            season_id: value.season_id.to_string(),
            season_slug: value.season_slug,
            season_number: value.season_number,
            title: value.title,
            episode_count: value.episode_count,
        }
    }
}

impl From<volt_model::player::PlayerTitleDetail> for PlayerTitleDetailType {
    fn from(value: volt_model::player::PlayerTitleDetail) -> Self {
        Self {
            media_features: value.media_features,
            metadata: async_graphql::Json(serde_json::json!({})),
            library: value.library.into(),
            title_ref: value.title_ref,
            title_id: value.title_id,
            kind: value.kind.into(),
            title: value.title,
            sort_title: value.sort_title,
            title_slug: value.title_slug,
            summary: value.summary,
            subtitle: value.subtitle,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            user_data: value.user_data.map(Into::into),
            runtime_ms: value.runtime_ms,
            metadata_complete: value.metadata_complete,
            playable_ref: value.playable_ref,
            bookmark: value.bookmark.map(Into::into),
            resume_entry: value.resume_entry.map(Into::into),
            next_up_entry: value.next_up_entry.map(Into::into),
            seasons: value.seasons.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::player::PlayerEpisodeEntry> for PlayerEpisodeEntryType {
    fn from(value: volt_model::player::PlayerEpisodeEntry) -> Self {
        Self {
            image_url: None,
            episode_id: value.episode_id.to_string(),
            playable_ref: value.playable_ref,
            title: value.title,
            episode_number: value.episode_number,
            summary: value.summary,
            runtime_ms: value.runtime_ms,
            bookmark: value.bookmark.map(Into::into),
            user_data: value.user_data.map(Into::into),
        }
    }
}

impl From<volt_model::player::PlayerSeasonDetail> for PlayerSeasonDetailType {
    fn from(value: volt_model::player::PlayerSeasonDetail) -> Self {
        Self {
            library: value.library.into(),
            title_ref: value.title_ref,
            title_id: value.title_id,
            title: value.title,
            title_slug: value.title_slug,
            summary: value.summary,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            season_id: value.season_id.to_string(),
            season_slug: value.season_slug,
            season_number: value.season_number,
            season_title: value.season_title,
            resume_entry: value.resume_entry.map(Into::into),
            next_up_entry: value.next_up_entry.map(Into::into),
            episodes: value.episodes.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::player::PlayerChapter> for PlayerChapterType {
    fn from(value: volt_model::player::PlayerChapter) -> Self {
        Self {
            title: value.title,
            start_position_ms: value.start_position_ms,
            end_position_ms: value.end_position_ms,
        }
    }
}

impl From<volt_model::player::PlayerAdjacentPlayable> for PlayerAdjacentPlayableType {
    fn from(value: volt_model::player::PlayerAdjacentPlayable) -> Self {
        Self {
            playable_ref: value.playable_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
        }
    }
}

impl From<volt_model::player::PlayerPlayable> for PlayerPlayableType {
    fn from(value: volt_model::player::PlayerPlayable) -> Self {
        Self {
            playable_ref: value.playable_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            media_id: value.media_id,
            library: value.library.into(),
            title_ref: value.title_ref,
            title_id: value.title_id,
            title: value.title,
            title_slug: value.title_slug,
            season_slug: value.season_slug,
            display_title: value.display_title,
            subtitle: value.subtitle,
            summary: value.summary,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            user_data: value.user_data.map(Into::into),
            bookmark: value.bookmark.map(Into::into),
            runtime_ms: value.runtime_ms,
            chapters: value.chapters.into_iter().map(Into::into).collect(),
            next_up_entry: value.next_up_entry.map(Into::into),
            previous_playable: value.previous_playable.map(Into::into),
            next_playable: value.next_playable.map(Into::into),
            previous_playable_ref: value.previous_playable_ref,
            next_playable_ref: value.next_playable_ref,
        }
    }
}

impl From<volt_model::library::SeriesDetail> for SeriesDetailType {
    fn from(value: volt_model::library::SeriesDetail) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            title: value.title,
            sort_title: value.sort_title,
            summary: value.summary,
            year: value.year,
            first_aired_on: value.first_aired_on,
            backdrop_url: volt_server_core::metadata::artwork_cache::background_url(
                value.poster_url.as_deref(),
            ),
            poster_url: value.poster_url,
            runtime_ms: value.runtime_ms,
            status: value.status,
            network: value.network,
            country: value.country,
            language: value.language,
            external_refs: value.external_refs.into_iter().map(Into::into).collect(),
            metadata_enrichment_state: value.metadata_enrichment_state.map(Into::into),
            metadata_provider: value.metadata_provider,
            metadata_enriched_at_ms: value.metadata_enriched_at_ms.map(Long),
            metadata_complete: value.metadata_complete,
            seasons: value.seasons.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::library::SeasonDetail> for SeasonDetailType {
    fn from(value: volt_model::library::SeasonDetail) -> Self {
        Self {
            id: value.id.to_string(),
            series_id: value.series_id.to_string(),
            season_number: value.season_number,
            title: value.title,
            episodes: value.episodes.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::library::EpisodeDetail> for EpisodeDetailType {
    fn from(value: volt_model::library::EpisodeDetail) -> Self {
        Self {
            id: value.id.to_string(),
            series_id: value.series_id.to_string(),
            season_id: value.season_id.to_string(),
            title: value.title,
            episode_number: value.episode_number,
            summary: value.summary,
            runtime_ms: value.runtime_ms,
            aired_on: value.aired_on,
            absolute_number: value.absolute_number,
            is_filler: value.is_filler,
            is_recap: value.is_recap,
            external_refs: value.external_refs.into_iter().map(Into::into).collect(),
            metadata_enrichment_state: value.metadata_enrichment_state.map(Into::into),
            metadata_provider: value.metadata_provider,
            metadata_enriched_at_ms: value.metadata_enriched_at_ms.map(Long),
            metadata_complete: value.metadata_complete,
            media_sources: value.media_sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<volt_model::library::MetadataExternalRef> for MetadataExternalRefType {
    fn from(value: volt_model::library::MetadataExternalRef) -> Self {
        Self {
            namespace: value.namespace,
            value: value.value,
        }
    }
}

impl From<volt_model::library::MetadataEnrichmentState> for MetadataEnrichmentStateType {
    fn from(value: volt_model::library::MetadataEnrichmentState) -> Self {
        match value {
            volt_model::library::MetadataEnrichmentState::LocalFallback => Self::LocalFallback,
            volt_model::library::MetadataEnrichmentState::SmgEnriched => Self::SmgEnriched,
        }
    }
}

impl From<volt_model::library::MediaSourceSummary> for MediaSourceType {
    fn from(value: volt_model::library::MediaSourceSummary) -> Self {
        Self {
            id: value.id.to_string(),
            library_root_id: value.library_root_id.to_string(),
            owner_kind: value.owner_kind.map(Into::into),
            owner_id: value.owner_id,
            path: value.path,
            relative_path: value.relative_path,
            display_name: value.display_name,
            file_size_bytes: Long(value.file_size_bytes),
            modified_at_ms: Long(value.modified_at_ms),
            source_signature_scheme: value.source_signature_scheme,
            source_signature_value: value.source_signature_value,
            availability: value.availability.into(),
            probe_status: value.probe_status.into(),
            probe_error: value.probe_error,
            technical_details: value.technical_details.map(Into::into),
        }
    }
}

impl From<volt_model::library::MediaSourceTechnicalDetails> for MediaSourceTechnicalDetailsType {
    fn from(value: volt_model::library::MediaSourceTechnicalDetails) -> Self {
        Self {
            duration_ms: value.duration_ms,
            container: value.container,
            video_codec: value.video_codec,
            video_profile: value.video_profile,
            video_level: value.video_level,
            video_bit_depth: value.video_bit_depth,
            video_ref_frames: value.video_ref_frames,
            video_is_interlaced: value.video_is_interlaced,
            video_rotation_degrees: value.video_rotation_degrees,
            video_sample_aspect_ratio: value.video_sample_aspect_ratio,
            video_display_aspect_ratio: value.video_display_aspect_ratio,
            video_is_anamorphic: value.video_is_anamorphic,
            video_chroma_subsampling: value.video_chroma_subsampling,
            width: value.width,
            height: value.height,
            frame_rate: value.frame_rate,
            bitrate_bps: value.bitrate_bps.map(Long),
            audio_tracks: value.audio_tracks.into_iter().map(Into::into).collect(),
            subtitle_tracks: value.subtitle_tracks.into_iter().map(Into::into).collect(),
            attachment_tracks: value
                .attachment_tracks
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

impl From<volt_model::library::MediaAttachmentTrack> for MediaAttachmentTrackType {
    fn from(value: volt_model::library::MediaAttachmentTrack) -> Self {
        Self {
            stream_index: value.stream_index,
            codec: value.codec,
            codec_tag: value.codec_tag,
            file_name: value.file_name,
            mime_type: value.mime_type,
            comment: value.comment,
            attached_picture: value.attached_picture,
        }
    }
}

impl From<volt_model::library::MediaAudioTrack> for MediaAudioTrackType {
    fn from(value: volt_model::library::MediaAudioTrack) -> Self {
        Self {
            stream_index: value.stream_index,
            codec: value.codec,
            profile: value.profile,
            language: value.language,
            channels: value.channels,
            bitrate_bps: value.bitrate_bps.map(Long),
            sample_rate_hz: value.sample_rate_hz,
            bit_depth: value.bit_depth,
            channel_layout: value.channel_layout,
            is_default: value.is_default,
            title: value.title,
        }
    }
}

impl From<volt_model::library::MediaSubtitleTrack> for MediaSubtitleTrackType {
    fn from(value: volt_model::library::MediaSubtitleTrack) -> Self {
        Self {
            stream_index: value.stream_index,
            codec: value.codec,
            language: value.language,
            is_default: value.is_default,
            is_forced: value.is_forced,
            is_sdh: value.is_sdh,
            title: value.title,
            delivery_kind: value.delivery_kind.into(),
        }
    }
}

impl From<volt_model::library::LibraryItemKind> for LibraryItemKindType {
    fn from(value: volt_model::library::LibraryItemKind) -> Self {
        match value {
            volt_model::library::LibraryItemKind::Movie => Self::Movie,
            volt_model::library::LibraryItemKind::Series => Self::Series,
            volt_model::library::LibraryItemKind::Season => Self::Season,
            volt_model::library::LibraryItemKind::Episode => Self::Episode,
        }
    }
}

impl From<volt_model::library::IngestStatus> for IngestStatusType {
    fn from(value: volt_model::library::IngestStatus) -> Self {
        match value {
            volt_model::library::IngestStatus::Discovered => Self::Discovered,
            volt_model::library::IngestStatus::Resolved => Self::Resolved,
            volt_model::library::IngestStatus::Unavailable => Self::Unavailable,
        }
    }
}

impl From<IngestStatusType> for volt_model::library::IngestStatus {
    fn from(value: IngestStatusType) -> Self {
        match value {
            IngestStatusType::Discovered => Self::Discovered,
            IngestStatusType::Resolved => Self::Resolved,
            IngestStatusType::Unavailable => Self::Unavailable,
        }
    }
}

impl From<volt_model::library::MetadataStatus> for MetadataStatusType {
    fn from(value: volt_model::library::MetadataStatus) -> Self {
        match value {
            volt_model::library::MetadataStatus::Pending => Self::Pending,
            volt_model::library::MetadataStatus::Complete => Self::Complete,
            volt_model::library::MetadataStatus::Failed => Self::Failed,
        }
    }
}

impl From<MetadataStatusType> for volt_model::library::MetadataStatus {
    fn from(value: MetadataStatusType) -> Self {
        match value {
            MetadataStatusType::Pending => Self::Pending,
            MetadataStatusType::Complete => Self::Complete,
            MetadataStatusType::Failed => Self::Failed,
        }
    }
}

impl From<volt_model::library::MediaSourceProbeStatus> for MediaSourceProbeStatusType {
    fn from(value: volt_model::library::MediaSourceProbeStatus) -> Self {
        match value {
            volt_model::library::MediaSourceProbeStatus::Pending => Self::Pending,
            volt_model::library::MediaSourceProbeStatus::Ready => Self::Ready,
            volt_model::library::MediaSourceProbeStatus::Failed => Self::Failed,
        }
    }
}

impl From<MediaSourceProbeStatusType> for volt_model::library::MediaSourceProbeStatus {
    fn from(value: MediaSourceProbeStatusType) -> Self {
        match value {
            MediaSourceProbeStatusType::Pending => Self::Pending,
            MediaSourceProbeStatusType::Ready => Self::Ready,
            MediaSourceProbeStatusType::Failed => Self::Failed,
        }
    }
}

impl From<volt_model::library::MediaSourceAvailability> for MediaSourceAvailabilityType {
    fn from(value: volt_model::library::MediaSourceAvailability) -> Self {
        match value {
            volt_model::library::MediaSourceAvailability::Available => Self::Available,
            volt_model::library::MediaSourceAvailability::Unavailable => Self::Unavailable,
        }
    }
}

impl From<MediaSourceAvailabilityType> for volt_model::library::MediaSourceAvailability {
    fn from(value: MediaSourceAvailabilityType) -> Self {
        match value {
            MediaSourceAvailabilityType::Available => Self::Available,
            MediaSourceAvailabilityType::Unavailable => Self::Unavailable,
        }
    }
}

impl From<volt_model::library::SubtitleDeliveryKind> for SubtitleDeliveryKindType {
    fn from(value: volt_model::library::SubtitleDeliveryKind) -> Self {
        match value {
            volt_model::library::SubtitleDeliveryKind::EmbeddedText => Self::EmbeddedText,
            volt_model::library::SubtitleDeliveryKind::EmbeddedImage => Self::EmbeddedImage,
            volt_model::library::SubtitleDeliveryKind::ExternalText => Self::ExternalText,
            volt_model::library::SubtitleDeliveryKind::ExternalImage => Self::ExternalImage,
        }
    }
}

impl From<LibraryIngestCandidateFilterInput> for IngestCandidateFilter {
    fn from(value: LibraryIngestCandidateFilterInput) -> Self {
        Self {
            ingest_status: value.ingest_status.map(Into::into),
            metadata_status: value.metadata_status.map(Into::into),
            probe_status: value.probe_status.map(Into::into),
            availability: value.availability.map(Into::into),
            search: value.search.map(|value| value.trim().to_string()),
        }
    }
}

pub fn parse_ingest_candidates_page_input(
    value: Option<ConnectionPageInput>,
) -> Result<IngestCandidatesPage, async_graphql::Error> {
    let default = IngestCandidatesPage::default();
    match value {
        None => Ok(default),
        Some(value) => {
            let limit = value.limit.unwrap_or(default.limit as i32);
            let offset = value.offset.unwrap_or(default.offset as i32);
            if limit <= 0 {
                return Err(async_graphql::Error::new("limit must be positive"));
            }
            if offset < 0 {
                return Err(async_graphql::Error::new("offset must be non-negative"));
            }
            IngestCandidatesPage::new(limit as u32, offset as u32)
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        }
    }
}

pub fn parse_library_browse_page_input(
    value: Option<ConnectionPageInput>,
) -> Result<LibraryBrowsePage, async_graphql::Error> {
    let default = LibraryBrowsePage::default();
    match value {
        None => Ok(default),
        Some(value) => {
            let limit = value.limit.unwrap_or(default.limit as i32);
            let offset = value.offset.unwrap_or(default.offset as i32);
            if limit <= 0 {
                return Err(async_graphql::Error::new("limit must be positive"));
            }
            if offset < 0 {
                return Err(async_graphql::Error::new("offset must be non-negative"));
            }
            LibraryBrowsePage::new(limit as u32, offset as u32)
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        }
    }
}
