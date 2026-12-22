use std::collections::HashMap;

use anyhow::Result;
use volt_model::identity::ids::{
    EpisodeId, IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeasonId, SeriesId,
};
use volt_model::library::{LibraryItemKind, LibraryRootSummary, MediaSourceTechnicalDetails};

use crate::audit::model::{ActionCommit, ActionContext, AuditActorRef};
use crate::library::commands::{
    AddLibraryRoot, AddLibraryRootPath, AddLibraryRootPathOutcome, RemoveLibraryRoot,
    RemoveLibraryRootPath, RemoveLibraryRootPathOutcome, RenameLibraryRoot,
    RenameLibraryRootOutcome, UpdateEpisodeMetadata, UpdateLibraryRootCollectionType,
    UpdateLibraryRootCollectionTypeOutcome, UpdateLibraryRootEnabled,
    UpdateLibraryRootEnabledOutcome, UpdateLibraryRootPath, UpdateLibraryRootPathOutcome,
    UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use crate::library::model::{IngestCandidateFilter, LibraryScanReport, ScannedMediaFile};
use crate::library::record::{
    EpisodeRecord, IngestCandidateWithSourceRecord, LibraryRootRecord, MediaSourceRecord,
    MetadataExternalRefRecord, MovieRecord, SeasonRecord, SeriesRecord,
};
use crate::metadata::model::{
    CandidateContext, ResolvedEpisodeMetadata, ResolvedMovieMetadata, TitleOverride, TitlePin,
};

pub trait LibraryRepository: Send + Sync {
    fn list_roots(&self) -> Result<Vec<LibraryRootRecord>>;
    fn get_root(&self, root_id: LibraryId) -> Result<Option<LibraryRootRecord>>;
    fn list_root_paths(&self, root_id: LibraryId) -> Result<Vec<String>>;
    fn configure_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: crate::library::commands::ConfigureLibraryRoot,
    ) -> Result<ActionCommit<LibraryRootSummary>>;
    fn remove_root_by_id(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        id: LibraryId,
    ) -> Result<Option<ActionCommit<LibraryRootSummary>>>;
    fn add_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: AddLibraryRoot,
    ) -> Result<ActionCommit<LibraryRootSummary>>;
    fn add_root_path_by_name(
        &self,
        command: AddLibraryRootPath,
    ) -> Result<AddLibraryRootPathOutcome>;
    fn remove_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRoot,
    ) -> Result<Option<ActionCommit<LibraryRootSummary>>>;
    fn remove_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRootPath,
    ) -> Result<RemoveLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>>;
    fn rename_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RenameLibraryRoot,
    ) -> Result<RenameLibraryRootOutcome<ActionCommit<LibraryRootSummary>>>;
    fn update_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootPath,
    ) -> Result<UpdateLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>>;
    fn update_root_collection_type(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootCollectionType,
    ) -> Result<UpdateLibraryRootCollectionTypeOutcome<ActionCommit<LibraryRootSummary>>>;
    fn update_root_enabled(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootEnabled,
    ) -> Result<UpdateLibraryRootEnabledOutcome<ActionCommit<LibraryRootSummary>>>;
    fn list_ingest_candidates(
        &self,
        root_id: Option<LibraryId>,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>>;
    fn list_ingest_candidates_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>>;
    fn list_ingest_candidates_page(
        &self,
        root_id: Option<LibraryId>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>>;
    fn list_ingest_candidates_page_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>>;
    fn count_ingest_candidates(&self, root_id: Option<LibraryId>) -> Result<u64>;
    fn count_ingest_candidates_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<u64>;
    /// Queues every title for a refresh, except those `skip_provider` supplied after
    /// `fresh_since_ms`.
    fn queue_metadata_hydration(&self, _skip_provider: &str, _fresh_since_ms: u64) -> Result<u64> {
        Ok(0)
    }
    /// What is already known about each file's title, in the same order.
    fn candidate_contexts(
        &self,
        candidates: &[IngestCandidateWithSourceRecord],
    ) -> Result<Vec<CandidateContext>> {
        Ok(vec![CandidateContext::default(); candidates.len()])
    }
    /// The files that belong to a movie or series.
    fn list_title_candidates(
        &self,
        _owner_kind: LibraryItemKind,
        _owner_id: &str,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        Ok(Vec::new())
    }
    /// The match and edits an admin made to a title.
    fn title_override(
        &self,
        _owner_kind: LibraryItemKind,
        _owner_id: &str,
    ) -> Result<TitleOverride> {
        Ok(TitleOverride::default())
    }
    /// Drops a title's current match and edits, optionally pins a new match, and queues
    /// its files.
    fn reset_title(
        &self,
        _owner_kind: LibraryItemKind,
        _owner_id: &str,
        _pin: Option<TitlePin>,
    ) -> Result<()> {
        anyhow::bail!("this library does not support changing a match")
    }
    /// Resolves a file into a known movie when it does not belong to one yet.
    fn resolve_movie_candidate_into(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedMovieMetadata,
        _title: Option<MovieId>,
    ) -> Result<MovieRecord> {
        self.resolve_movie_candidate(candidate_id, metadata)
    }
    /// Resolves a file into a known series when it does not belong to one yet.
    fn resolve_episode_candidate_into(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedEpisodeMetadata,
        _series: Option<SeriesId>,
    ) -> Result<EpisodeRecord> {
        self.resolve_episode_candidate(candidate_id, metadata)
    }
    fn list_pending_metadata_candidates(
        &self,
        limit: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>>;
    fn resolve_movie_candidate(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedMovieMetadata,
    ) -> Result<MovieRecord>;
    fn resolve_episode_candidate(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedEpisodeMetadata,
    ) -> Result<EpisodeRecord>;
    fn mark_metadata_failed(&self, candidate_id: IngestCandidateId) -> Result<()>;
    /// The exact upload date (YYYY-MM-DD) of a downloaded video.
    fn set_movie_release_date(&self, _movie_id: MovieId, _date: Option<String>) -> Result<()> {
        Ok(())
    }
    fn list_movies_page(
        &self,
        root_ids: &[LibraryId],
        limit: u32,
        offset: u32,
    ) -> Result<Vec<MovieRecord>>;
    fn list_recent_movies(&self, root_ids: &[LibraryId], limit: u32) -> Result<Vec<MovieRecord>>;
    fn list_movies(&self, root_ids: &[LibraryId]) -> Result<Vec<MovieRecord>>;
    fn list_movie_genres(&self, root_ids: &[LibraryId]) -> Result<Vec<String>>;
    fn list_genres_for_movie(&self, movie_id: MovieId) -> Result<Vec<String>>;
    fn count_movies(&self, root_ids: &[LibraryId]) -> Result<u64>;
    fn get_movie(&self, movie_id: MovieId) -> Result<Option<MovieRecord>>;
    fn update_movie_metadata(
        &self,
        movie_id: MovieId,
        update: &UpdateMovieMetadata,
    ) -> Result<Option<MovieRecord>>;
    fn update_movie_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        update: &UpdateMovieMetadata,
    ) -> Result<Option<ActionCommit<MovieRecord>>>;
    fn update_movie_poster_url(
        &self,
        movie_id: MovieId,
        poster_url: Option<&str>,
    ) -> Result<Option<MovieRecord>>;
    fn update_movie_poster_url_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<MovieRecord>>>;
    fn get_media_source(&self, media_source_id: MediaSourceId)
    -> Result<Option<MediaSourceRecord>>;
    fn list_media_sources_for_movie(&self, movie_id: MovieId) -> Result<Vec<MediaSourceRecord>>;
    fn merge_movie_versions(&self, primary_id: MovieId, secondary_ids: &[MovieId]) -> Result<u64>;
    fn delete_alternate_movie_sources(&self, movie_id: MovieId) -> Result<u64>;
    /// The width in pixels of the best version of each film and show, by its id.
    fn best_video_widths(&self, root_id: LibraryId) -> Result<HashMap<String, u32>>;
    fn list_series_page(
        &self,
        root_ids: &[LibraryId],
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SeriesRecord>>;
    fn list_recent_series(&self, root_ids: &[LibraryId], limit: u32) -> Result<Vec<SeriesRecord>>;
    fn list_series(&self, root_ids: &[LibraryId]) -> Result<Vec<SeriesRecord>>;
    fn count_series(&self, root_ids: &[LibraryId]) -> Result<u64>;
    fn get_series(&self, series_id: SeriesId) -> Result<Option<SeriesRecord>>;
    fn update_series_metadata(
        &self,
        series_id: SeriesId,
        update: &UpdateSeriesMetadata,
    ) -> Result<Option<SeriesRecord>>;
    fn update_series_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: SeriesId,
        update: &UpdateSeriesMetadata,
    ) -> Result<Option<ActionCommit<SeriesRecord>>>;
    fn update_series_poster_url(
        &self,
        series_id: SeriesId,
        poster_url: Option<&str>,
    ) -> Result<Option<SeriesRecord>>;
    fn update_series_poster_url_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: SeriesId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<SeriesRecord>>>;
    fn list_seasons_for_series(&self, series_id: SeriesId) -> Result<Vec<SeasonRecord>>;
    fn get_season(&self, season_id: SeasonId) -> Result<Option<SeasonRecord>>;
    fn update_season_metadata(
        &self,
        season_id: SeasonId,
        update: &UpdateSeasonMetadata,
    ) -> Result<Option<SeasonRecord>>;
    fn update_season_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        season_id: SeasonId,
        update: &UpdateSeasonMetadata,
    ) -> Result<Option<ActionCommit<SeasonRecord>>>;
    fn list_episodes_for_series(&self, series_id: SeriesId) -> Result<Vec<EpisodeRecord>>;
    /// Bulk series reads avoid a database round trip for every episode.
    fn list_media_sources_for_series(&self, series_id: SeriesId) -> Result<Vec<MediaSourceRecord>> {
        let mut sources = Vec::new();
        for episode in self.list_episodes_for_series(series_id)? {
            sources.extend(self.list_media_sources_for_episode(episode.id)?);
        }
        Ok(sources)
    }
    fn list_episode_external_refs_for_series(&self, series_id: SeriesId) -> Result<Vec<MetadataExternalRefRecord>> {
        let mut refs = Vec::new();
        for episode in self.list_episodes_for_series(series_id)? {
            refs.extend(self.list_external_refs_for_owner(LibraryItemKind::Episode, &episode.id.to_string())?);
        }
        Ok(refs)
    }
    fn get_episode(&self, episode_id: EpisodeId) -> Result<Option<EpisodeRecord>>;
    fn update_episode_metadata(
        &self,
        episode_id: EpisodeId,
        update: &UpdateEpisodeMetadata,
    ) -> Result<Option<EpisodeRecord>>;
    fn update_episode_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        episode_id: EpisodeId,
        update: &UpdateEpisodeMetadata,
    ) -> Result<Option<ActionCommit<EpisodeRecord>>>;
    fn list_media_sources_for_episode(
        &self,
        episode_id: EpisodeId,
    ) -> Result<Vec<MediaSourceRecord>>;
    fn list_external_refs_for_owner(
        &self,
        owner_kind: LibraryItemKind,
        owner_id: &str,
    ) -> Result<Vec<MetadataExternalRefRecord>>;
    fn list_root_ids_for_external_ref(
        &self,
        owner_kind: LibraryItemKind,
        namespace: &str,
        value: &str,
    ) -> Result<Vec<LibraryId>>;
    fn reconcile_root_scan(
        &self,
        root: &LibraryRootRecord,
        scanned_files: &[ScannedMediaFile],
        scan_complete: bool,
    ) -> Result<LibraryScanReport>;
    fn list_pending_probe_sources(&self, limit: u32) -> Result<Vec<MediaSourceRecord>>;
    fn apply_probe_success(
        &self,
        media_source_id: MediaSourceId,
        technical_details: &MediaSourceTechnicalDetails,
    ) -> Result<MediaSourceRecord>;
    fn apply_probe_failure(
        &self,
        media_source_id: MediaSourceId,
        error_message: &str,
    ) -> Result<MediaSourceRecord>;
}
