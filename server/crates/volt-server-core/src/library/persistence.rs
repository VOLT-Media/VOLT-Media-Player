use anyhow::{Result, anyhow};
use std::collections::{HashMap, HashSet};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    EpisodeId, IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeasonId, SeriesId,
};
use volt_model::library::{
    LibraryItemKind, LibraryRootSummary, MediaSourceAvailability, MediaSourceTechnicalDetails,
};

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
use crate::library::queries::LIST_INGEST_CANDIDATES;
use crate::library::record::{
    EpisodeRecord, IngestCandidateWithSourceRecord, LibraryRootRecord, MediaSourceRecord,
    MetadataExternalRefRecord, MovieRecord, SeasonRecord, SeriesRecord,
};
use crate::library::repository::LibraryRepository;
use crate::metadata::model::{
    CandidateContext, LockedField, ResolvedEpisodeMetadata, ResolvedMovieMetadata, TitleOverride,
    TitlePin,
};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, StoreDatastore};

mod metadata_ops;
mod overrides;
mod root_ops;
mod rows;
mod scan_ops;

use metadata_ops::*;
use overrides::{candidate_contexts_tx, load_override, reset_title_tx};
use rows::*;
use scan_ops::*;

#[derive(Clone)]
pub struct StoreLibraryRepository {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for StoreLibraryRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoreLibraryRepository")
            .finish_non_exhaustive()
    }
}

impl StoreLibraryRepository {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn datastore(&self) -> StoreDatastore {
        self.datastore.clone()
    }
}

fn source_technical_runtime_ms(candidate: &IngestCandidateWithSourceRecord) -> Option<u64> {
    candidate
        .source
        .technical_details_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<MediaSourceTechnicalDetails>(json).ok())
        .and_then(|details| details.duration_ms)
}

const MOVIE_SELECT_COLUMNS: &str = "
    movie_id,
    library_root_id,
    title,
    sort_title,
    summary,
    release_year,
    release_date,
    poster_url,
    runtime_ms,
    status,
    studio,
    language,
    metadata_enrichment_state,
    metadata_provider,
    metadata_enriched_at_ms,
    metadata_complete,
    created_at_ms,
    updated_at_ms
";

const SERIES_SELECT_COLUMNS: &str = "
    series_id,
    library_root_id,
    title,
    sort_title,
    summary,
    year,
    first_aired_on,
    poster_url,
    runtime_ms,
    status,
    network,
    country,
    language,
    metadata_enrichment_state,
    metadata_provider,
    metadata_enriched_at_ms,
    metadata_complete,
    created_at_ms,
    updated_at_ms
";

const EPISODE_SELECT_COLUMNS: &str = "
    episode_id,
    series_id,
    season_id,
    title,
    episode_number,
    summary,
    runtime_ms,
    aired_on,
    absolute_number,
    is_filler,
    is_recap,
    metadata_enrichment_state,
    metadata_provider,
    metadata_enriched_at_ms,
    metadata_complete,
    created_at_ms,
    updated_at_ms
";

impl LibraryRepository for StoreLibraryRepository {
    fn list_roots(&self) -> Result<Vec<LibraryRootRecord>> {
        root_ops::list_roots(self.datastore())
    }

    fn get_root(&self, root_id: LibraryId) -> Result<Option<LibraryRootRecord>> {
        root_ops::get_root(self.datastore(), root_id)
    }

    fn list_root_paths(&self, root_id: LibraryId) -> Result<Vec<String>> {
        root_ops::list_root_paths(self.datastore(), root_id)
    }

    fn configure_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: crate::library::commands::ConfigureLibraryRoot,
    ) -> Result<ActionCommit<LibraryRootSummary>> {
        root_ops::configure_root(self.datastore(), action_context, audit_actor, command)
    }

    fn remove_root_by_id(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        id: LibraryId,
    ) -> Result<Option<ActionCommit<LibraryRootSummary>>> {
        root_ops::remove_root(
            self.datastore(),
            action_context,
            audit_actor,
            root_ops::RootSelector::Id(id),
        )
    }

    fn add_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: AddLibraryRoot,
    ) -> Result<ActionCommit<LibraryRootSummary>> {
        root_ops::add_root(self.datastore(), action_context, audit_actor, command)
    }

    fn remove_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRoot,
    ) -> Result<Option<ActionCommit<LibraryRootSummary>>> {
        root_ops::remove_root(
            self.datastore(),
            action_context,
            audit_actor,
            root_ops::RootSelector::Name(command.name),
        )
    }

    fn add_root_path_by_name(
        &self,
        command: AddLibraryRootPath,
    ) -> Result<AddLibraryRootPathOutcome> {
        root_ops::add_root_path_by_name(self.datastore(), command)
    }

    fn remove_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRootPath,
    ) -> Result<RemoveLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>> {
        root_ops::remove_root_path_by_name(self.datastore(), action_context, audit_actor, command)
    }

    fn rename_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RenameLibraryRoot,
    ) -> Result<RenameLibraryRootOutcome<ActionCommit<LibraryRootSummary>>> {
        root_ops::rename_root_by_name(self.datastore(), action_context, audit_actor, command)
    }

    fn update_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootPath,
    ) -> Result<UpdateLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>> {
        root_ops::update_root_path_by_name(self.datastore(), action_context, audit_actor, command)
    }

    fn update_root_collection_type(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootCollectionType,
    ) -> Result<UpdateLibraryRootCollectionTypeOutcome<ActionCommit<LibraryRootSummary>>> {
        root_ops::update_root_collection_type(
            self.datastore(),
            action_context,
            audit_actor,
            command,
        )
    }

    fn update_root_enabled(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootEnabled,
    ) -> Result<UpdateLibraryRootEnabledOutcome<ActionCommit<LibraryRootSummary>>> {
        root_ops::update_root_enabled(self.datastore(), action_context, audit_actor, command)
    }

    fn list_ingest_candidates(
        &self,
        root_id: Option<LibraryId>,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        self.list_ingest_candidates_filtered(root_id, &IngestCandidateFilter::default())
    }

    fn list_ingest_candidates_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        self.list_ingest_candidates_page_filtered(root_id, filter, u32::MAX, 0)
    }

    fn list_ingest_candidates_page(
        &self,
        root_id: Option<LibraryId>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        self.list_ingest_candidates_page_filtered(
            root_id,
            &IngestCandidateFilter::default(),
            limit,
            offset,
        )
    }

    fn list_ingest_candidates_page_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        let datastore = self.datastore();
        let mut sql = ingest_candidates_runtime_select();
        let mut params = Vec::new();
        append_ingest_candidates_where_clause(&mut sql, &mut params, root_id, filter);
        sql.push_str(
            " order by c.discovered_at_ms asc, c.ingest_candidate_id asc limit {} offset {}",
        );
        params.push(SqlArg::I64(i64::from(limit)));
        params.push(SqlArg::I64(i64::from(offset)));
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter()
                .map(map_ingest_candidate_with_source_record)
                .collect()
        })
    }

    fn count_ingest_candidates(&self, root_id: Option<LibraryId>) -> Result<u64> {
        self.count_ingest_candidates_filtered(root_id, &IngestCandidateFilter::default())
    }

    fn count_ingest_candidates_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<u64> {
        let datastore = self.datastore();
        let mut sql = "
            select count(*) as total_count
            from ingest_candidates c
            inner join media_sources s on s.media_source_id = c.media_source_id
        "
        .to_string();
        let mut params = Vec::new();
        append_ingest_candidates_where_clause(&mut sql, &mut params, root_id, filter);
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(datastore.read_exec(), &sql, &params)
                .await?
                .as_ref()
                .map(|row| row.i64("total_count"))
                .transpose()?
                .unwrap_or(0);
            u64_from_i64(count, "ingest candidate count")
        })
    }

    fn queue_metadata_hydration(&self, skip_provider: &str, fresh_since_ms: u64) -> Result<u64> {
        let datastore = self.datastore();
        let skip_provider = skip_provider.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "queue_metadata_hydration", move |tx| {
                let skip_provider = skip_provider.clone();
                Box::pin(async move {
                    let fresh_since = SqlArg::I64(i64_from_u64(fresh_since_ms, "fresh_since_ms")?);
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE ingest_candidates SET metadata_status = 'pending'
                         WHERE metadata_status != 'pending' AND ingest_status != 'unavailable'
                         AND media_source_id IN (SELECT s.media_source_id FROM media_sources s
                             JOIN library_roots r ON r.library_root_id = s.library_root_id
                             WHERE s.probe_status = 'ready' AND s.availability_status = 'available' AND r.enabled = {}
                             AND NOT EXISTS (SELECT 1 FROM movies m
                                 WHERE s.owner_kind = 'movie' AND m.movie_id = s.owner_id
                                 AND m.metadata_provider = {} AND m.metadata_enriched_at_ms > {})
                             AND NOT EXISTS (SELECT 1 FROM episodes e
                                 WHERE s.owner_kind = 'episode' AND e.episode_id = s.owner_id
                                 AND e.metadata_provider = {} AND e.metadata_enriched_at_ms > {}))",
                        &[
                            SqlArg::Bool(true),
                            SqlArg::Text(skip_provider.clone()),
                            fresh_since.clone(),
                            SqlArg::Text(skip_provider),
                            fresh_since,
                        ],
                    )
                    .await
                })
            })
            .await
        })
    }

    fn candidate_contexts(
        &self,
        candidates: &[IngestCandidateWithSourceRecord],
    ) -> Result<Vec<CandidateContext>> {
        let datastore = self.datastore();
        let candidates = std::sync::Arc::new(candidates.to_vec());
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "metadata_candidate_contexts", move |tx| {
                let candidates = std::sync::Arc::clone(&candidates);
                Box::pin(async move { candidate_contexts_tx(tx, &candidates).await })
            })
            .await
        })
    }

    fn list_title_candidates(
        &self,
        owner_kind: LibraryItemKind,
        owner_id: &str,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        let datastore = self.datastore();
        let mut sql = ingest_candidates_runtime_select();
        sql.push_str(match owner_kind {
            LibraryItemKind::Movie => " where s.owner_kind = 'movie' and s.owner_id = {}",
            LibraryItemKind::Series => {
                " where s.owner_kind = 'episode' and s.owner_id in (
                      select episode_id from episodes where series_id = {})"
            }
            _ => return Ok(Vec::new()),
        });
        sql.push_str(
            " and c.ingest_status != 'unavailable' and s.availability_status = 'available'
              and s.probe_status = 'ready' order by s.relative_path, s.media_source_id",
        );
        let owner_id = owner_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(datastore.read_exec(), &sql, &[SqlArg::Text(owner_id)])
                .await?
                .iter()
                .map(map_ingest_candidate_with_source_record)
                .collect()
        })
    }

    fn title_override(
        &self,
        owner_kind: LibraryItemKind,
        owner_id: &str,
    ) -> Result<TitleOverride> {
        let datastore = self.datastore();
        let owner_id = owner_id.to_string();
        wait_for_sql(async move {
            load_override(datastore.read_exec(), owner_kind, &owner_id).await
        })
    }

    fn reset_title(
        &self,
        owner_kind: LibraryItemKind,
        owner_id: &str,
        pin: Option<TitlePin>,
    ) -> Result<()> {
        let datastore = self.datastore();
        let owner_id = owner_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "reset_title_match", move |tx| {
                let owner_id = owner_id.clone();
                let pin = pin.clone();
                Box::pin(async move { reset_title_tx(tx, owner_kind, &owner_id, pin).await })
            })
            .await
        })
    }

    fn list_pending_metadata_candidates(
        &self,
        limit: u32,
    ) -> Result<Vec<IngestCandidateWithSourceRecord>> {
        let datastore = self.datastore();
        let mut sql = ingest_candidates_runtime_select();
        sql.push_str(
            "
            where c.metadata_status = 'pending'
              and c.ingest_status != 'unavailable'
              and s.availability_status = 'available'
              and s.probe_status = 'ready'
              and s.library_root_id in (select library_root_id from library_roots where enabled = {})
            order by c.updated_at_ms asc, c.ingest_candidate_id asc
            limit {}
            ",
        );
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                &sql,
                &[SqlArg::Bool(true), SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter()
                .map(map_ingest_candidate_with_source_record)
                .collect()
        })
    }

    fn resolve_movie_candidate(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedMovieMetadata,
    ) -> Result<MovieRecord> {
        self.resolve_movie_candidate_into(candidate_id, metadata, None)
    }

    fn resolve_movie_candidate_into(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedMovieMetadata,
        title: Option<MovieId>,
    ) -> Result<MovieRecord> {
        let datastore = self.datastore();
        let metadata = metadata.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "resolve_movie_candidate", move |tx| {
                let metadata = metadata.clone();
                Box::pin(async move {
                    let candidate = load_ingest_candidate_with_source_tx(tx, candidate_id)
                        .await?
                        .ok_or_else(|| anyhow!("ingest candidate not found"))?;
                    let fallback_runtime_ms = source_technical_runtime_ms(&candidate);
                    let movie = upsert_movie_tx(
                        tx,
                        candidate.candidate.library_root_id,
                        &metadata,
                        fallback_runtime_ms,
                        candidate
                            .source
                            .owner_id
                            .as_deref()
                            .filter(|_| candidate.source.owner_kind == Some(LibraryItemKind::Movie))
                            .map(str::parse)
                            .transpose()?
                            .or(title),
                    )
                    .await?;
                    attach_source_owner_tx(
                        tx,
                        candidate.source.id,
                        LibraryItemKind::Movie,
                        movie.id.to_string(),
                    )
                    .await?;
                    let refs_locked =
                        refs_locked_tx(tx, LibraryItemKind::Movie, &movie.id.to_string()).await?;
                    sync_external_refs_tx(
                        tx,
                        LibraryItemKind::Movie,
                        &movie.id.to_string(),
                        &metadata.external_refs,
                        refs_locked
                            || should_preserve_existing_refs(
                                movie.metadata_enrichment_state,
                                metadata.enrichment_state,
                            ),
                    )
                    .await?;
                    mark_metadata_complete_tx(tx, candidate_id).await?;
                    load_movie(SqlExec::Tx(tx), movie.id)
                        .await?
                        .ok_or_else(|| anyhow!("movie not found after metadata resolution"))
                })
            })
            .await
        })
    }

    fn resolve_episode_candidate(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedEpisodeMetadata,
    ) -> Result<EpisodeRecord> {
        self.resolve_episode_candidate_into(candidate_id, metadata, None)
    }

    fn resolve_episode_candidate_into(
        &self,
        candidate_id: IngestCandidateId,
        metadata: &ResolvedEpisodeMetadata,
        series: Option<SeriesId>,
    ) -> Result<EpisodeRecord> {
        let target_series = series;
        let datastore = self.datastore();
        let metadata = metadata.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "resolve_episode_candidate", move |tx| {
                let metadata = metadata.clone();
                Box::pin(async move {
                    let candidate = load_ingest_candidate_with_source_tx(tx, candidate_id)
                        .await?
                        .ok_or_else(|| anyhow!("ingest candidate not found"))?;
                    let existing_series_id =
                        if candidate.source.owner_kind == Some(LibraryItemKind::Episode) {
                            if let Some(id) = candidate.source.owner_id.as_deref() {
                                load_episode(SqlExec::Tx(tx), id.parse()?)
                                    .await?
                                    .map(|episode| episode.series_id)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                    let series = upsert_series_tx(
                        tx,
                        candidate.candidate.library_root_id,
                        &metadata.series,
                        existing_series_id.or(target_series),
                    )
                    .await?;
                    let refs_locked =
                        refs_locked_tx(tx, LibraryItemKind::Series, &series.id.to_string()).await?;
                    sync_external_refs_tx(
                        tx,
                        LibraryItemKind::Series,
                        &series.id.to_string(),
                        &metadata.series.external_refs,
                        refs_locked
                            || should_preserve_existing_refs(
                                series.metadata_enrichment_state,
                                metadata.series.enrichment_state,
                            ),
                    )
                    .await?;
                    let season = upsert_season_tx(tx, series.id, metadata.season_number).await?;
                    if candidate.source.owner_kind == Some(LibraryItemKind::Episode)
                        && let Some(id) = candidate.source.owner_id.as_deref()
                    {
                        renumber_episode_tx(tx, id, &season, metadata.episode_number).await?;
                    }
                    let episode = upsert_episode_tx(
                        tx,
                        series.id,
                        season.id,
                        &metadata,
                        source_runtime_ms(&candidate.source),
                    )
                    .await?;
                    attach_source_owner_tx(
                        tx,
                        candidate.source.id,
                        LibraryItemKind::Episode,
                        episode.id.to_string(),
                    )
                    .await?;
                    let refs_locked =
                        refs_locked_tx(tx, LibraryItemKind::Episode, &episode.id.to_string()).await?;
                    sync_external_refs_tx(
                        tx,
                        LibraryItemKind::Episode,
                        &episode.id.to_string(),
                        &metadata.external_refs,
                        refs_locked
                            || should_preserve_existing_refs(
                                episode.metadata_enrichment_state,
                                metadata.enrichment_state,
                            ),
                    )
                    .await?;
                    mark_metadata_complete_tx(tx, candidate_id).await?;
                    load_episode(SqlExec::Tx(tx), episode.id)
                        .await?
                        .ok_or_else(|| anyhow!("episode not found after metadata resolution"))
                })
            })
            .await
        })
    }

    fn set_movie_release_date(&self, movie_id: MovieId, date: Option<String>) -> Result<()> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "set_movie_release_date", move |tx| {
                let date = date.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update movies set release_date = {} where movie_id = {}",
                        &[SqlArg::OptText(date), SqlArg::Text(movie_id.to_string())],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    fn mark_metadata_failed(&self, candidate_id: IngestCandidateId) -> Result<()> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "mark_metadata_failed", move |tx| {
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update ingest_candidates
                        set metadata_status = 'failed',
                            updated_at_ms = {}
                        where ingest_candidate_id = {}
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                            SqlArg::Text(candidate_id.to_string()),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    fn list_movies_page(
        &self,
        root_ids: &[LibraryId],
        limit: u32,
        offset: u32,
    ) -> Result<Vec<MovieRecord>> {
        if root_ids.is_empty() {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {MOVIE_SELECT_COLUMNS}
            from movies
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = movies.movie_id
                  and availability_status = 'available'
              )
            order by title asc, movie_id asc
            limit {{}} offset {{}}
            "
        );
        let params = completed_root_ids_with_page_params(root_ids, limit, offset);
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_movie_sql_row).collect()
        })
    }

    fn list_recent_movies(&self, root_ids: &[LibraryId], limit: u32) -> Result<Vec<MovieRecord>> {
        if root_ids.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {MOVIE_SELECT_COLUMNS}
            from movies
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = movies.movie_id
                  and availability_status = 'available'
              )
            order by updated_at_ms desc, movie_id asc
            limit {{}}
            "
        );
        let mut params = completed_root_ids_only_params(root_ids);
        params.push(SqlArg::I64(i64::from(limit)));
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_movie_sql_row).collect()
        })
    }

    fn list_movies(&self, root_ids: &[LibraryId]) -> Result<Vec<MovieRecord>> {
        if root_ids.is_empty() {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {MOVIE_SELECT_COLUMNS}
            from movies
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = movies.movie_id
                  and availability_status = 'available'
              )
            order by title asc, movie_id asc
            "
        );
        let params = completed_root_ids_only_params(root_ids);
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_movie_sql_row).collect()
        })
    }

    fn best_video_widths(&self, root_id: LibraryId) -> Result<HashMap<String, u32>> {
        let datastore = self.datastore();
        let root = SqlArg::Text(root_id.to_string());
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select owner_id as title_id, max(width) as width
            from media_sources
            where library_root_id = {} and owner_kind = 'movie'
              and availability_status = 'available' and width is not null
            group by owner_id
            union all
            select episodes.series_id as title_id, max(media_sources.width) as width
            from media_sources
            join episodes on episodes.episode_id = media_sources.owner_id
            where media_sources.library_root_id = {} and media_sources.owner_kind = 'episode'
              and media_sources.availability_status = 'available' and media_sources.width is not null
            group by episodes.series_id
            ",
                &[root.clone(), root],
            )
            .await?;
            rows.iter()
                .map(|row| Ok((row.text("title_id")?, u32::try_from(row.i64("width")?)?)))
                .collect()
        })
    }

    fn list_movie_genres(&self, root_ids: &[LibraryId]) -> Result<Vec<String>> {
        if root_ids.is_empty() {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select min(g.genre) as genre
            from movie_genres g
            inner join movies m on m.movie_id = g.movie_id
            where m.metadata_complete = {{}}
              and m.library_root_id in ({in_clause})
              and exists (
                select 1
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = m.movie_id
                  and availability_status = 'available'
              )
            group by lower(g.genre)
            order by lower(g.genre) asc
            "
        );
        let params = completed_root_ids_only_params(root_ids);
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            Ok(rows
                .iter()
                .map(|row| row.text("genre"))
                .collect::<Result<Vec<_>>>()?)
        })
    }

    fn list_genres_for_movie(&self, movie_id: MovieId) -> Result<Vec<String>> {
        let datastore = self.datastore();
        let params = vec![SqlArg::Text(movie_id.to_string())];
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "select genre from movie_genres where movie_id = {} order by position_index",
                &params,
            )
            .await?;
            rows.iter()
                .map(|row| row.text("genre"))
                .collect::<Result<Vec<_>>>()
        })
    }

    fn count_movies(&self, root_ids: &[LibraryId]) -> Result<u64> {
        if root_ids.is_empty() {
            return Ok(0);
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select count(*) as total_count
            from movies
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from media_sources
                where owner_kind = 'movie'
                  and owner_id = movies.movie_id
                  and availability_status = 'available'
              )
            "
        );
        let params = completed_root_ids_only_params(root_ids);
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(datastore.read_exec(), &sql, &params)
                .await?
                .as_ref()
                .map(|row| row.i64("total_count"))
                .transpose()?
                .unwrap_or(0);
            u64_from_i64(count, "movie count")
        })
    }

    fn get_movie(&self, movie_id: MovieId) -> Result<Option<MovieRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move { load_movie(datastore.read_exec(), movie_id).await })
    }

    fn update_movie_metadata(
        &self,
        movie_id: MovieId,
        update: &UpdateMovieMetadata,
    ) -> Result<Option<MovieRecord>> {
        let datastore = self.datastore();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_movie_metadata", move |tx| {
                let update = update.clone();
                Box::pin(async move { update_movie_metadata_tx(tx, movie_id, &update).await })
            })
            .await
        })
    }

    fn update_movie_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        update: &UpdateMovieMetadata,
    ) -> Result<Option<ActionCommit<MovieRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_movie_metadata_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let update = update.clone();
                    Box::pin(async move {
                        update_movie_metadata_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            movie_id,
                            &update,
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn update_movie_poster_url(
        &self,
        movie_id: MovieId,
        poster_url: Option<&str>,
    ) -> Result<Option<MovieRecord>> {
        let datastore = self.datastore();
        let poster_url = poster_url.map(str::to_string);
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_movie_poster_url", move |tx| {
                let poster_url = poster_url.clone();
                Box::pin(async move {
                    update_movie_poster_url_tx(tx, movie_id, poster_url.as_deref()).await
                })
            })
            .await
        })
    }

    fn update_movie_poster_url_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<MovieRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let poster_url = poster_url.map(str::to_string);
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_movie_poster_url_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let poster_url = poster_url.clone();
                    Box::pin(async move {
                        update_movie_poster_url_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            movie_id,
                            poster_url.as_deref(),
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn get_media_source(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Option<MediaSourceRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                select
                    media_source_id,
                    library_root_id,
                    owner_kind,
                    owner_id,
                    absolute_path,
                    relative_path,
                    display_name,
                    file_size_bytes,
                    modified_at_ms,
                    source_signature_scheme,
                    source_signature_value,
                    file_signature,
                    availability_status,
                    probe_status,
                    probe_error,
                    technical_details_json,
                    created_at_ms,
                    updated_at_ms,
                    last_seen_at_ms,
                    unavailable_at_ms
                from media_sources
                where media_source_id = {}
                limit 1
                ",
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?
            .as_ref()
            .map(map_media_source_record)
            .transpose()
        })
    }

    fn list_media_sources_for_movie(&self, movie_id: MovieId) -> Result<Vec<MediaSourceRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select
                media_source_id,
                library_root_id,
                owner_kind,
                owner_id,
                absolute_path,
                relative_path,
                display_name,
                file_size_bytes,
                modified_at_ms,
                source_signature_scheme,
                source_signature_value,
                file_signature,
                availability_status,
                probe_status,
                probe_error,
                technical_details_json,
                created_at_ms,
                updated_at_ms,
                last_seen_at_ms,
                unavailable_at_ms
            from media_sources
            where owner_kind = 'movie'
              and owner_id = {}
              and availability_status = 'available'
            order by created_at_ms asc, media_source_id asc
            ",
                &[SqlArg::Text(movie_id.to_string())],
            )
            .await?;
            rows.iter().map(map_media_source_sql_row).collect()
        })
    }

    fn merge_movie_versions(&self, primary_id: MovieId, secondary_ids: &[MovieId]) -> Result<u64> {
        if secondary_ids.is_empty() {
            return Ok(0);
        }

        let datastore = self.datastore();
        let secondary_ids = secondary_ids.to_vec();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "merge_movie_versions", move |tx| {
                let secondary_ids = secondary_ids.clone();
                Box::pin(async move {
                    let owner_ids = secondary_ids
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>();
                    let owner_id_placeholders = sql_in_clause(owner_ids.len());
                    let args = owner_ids.into_iter().map(SqlArg::Text).collect::<Vec<_>>();
                    let rows = SqlRuntime::fetch_all(
                        SqlExec::Tx(tx),
                        &format!(
                            "
                            select media_source_id, owner_id
                            from media_sources
                            where owner_kind = 'movie'
                              and owner_id in ({owner_id_placeholders})
                              and availability_status = 'available'
                            order by created_at_ms asc, media_source_id asc
                            "
                        ),
                        &args,
                    )
                    .await?;
                    let source_links = rows
                        .iter()
                        .map(|row| {
                            let source_id =
                                row.text("media_source_id")?
                                    .parse::<MediaSourceId>()
                                    .map_err(|error| anyhow!("invalid media_source_id: {error}"))?;
                            let alternate_id = row
                                .text("owner_id")?
                                .parse::<MovieId>()
                                .map_err(|error| anyhow!("invalid owner_id: {error}"))?;
                            Ok((source_id, alternate_id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let moved_sources = u64::try_from(source_links.len())?;
                    let created_at_ms = i64_from_u64(TimestampMs::now().0, "created_at_ms")?;
                    for (source_id, alternate_id) in source_links {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "
                            insert into movie_version_links (
                                primary_movie_id,
                                alternate_movie_id,
                                media_source_id,
                                created_at_ms
                            )
                            values ({}, {}, {}, {})
                            on conflict (media_source_id) do update set
                                primary_movie_id = excluded.primary_movie_id,
                                alternate_movie_id = excluded.alternate_movie_id,
                                created_at_ms = excluded.created_at_ms
                            ",
                            &[
                                SqlArg::Text(primary_id.to_string()),
                                SqlArg::Text(alternate_id.to_string()),
                                SqlArg::Text(source_id.to_string()),
                                SqlArg::I64(created_at_ms),
                            ],
                        )
                        .await?;
                        attach_source_owner_tx(
                            tx,
                            source_id,
                            LibraryItemKind::Movie,
                            primary_id.to_string(),
                        )
                        .await?;
                    }
                    Ok(moved_sources)
                })
            })
            .await
        })
    }

    fn delete_alternate_movie_sources(&self, movie_id: MovieId) -> Result<u64> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "delete_alternate_movie_sources", move |tx| {
                Box::pin(async move {
                    let primary_rows = SqlRuntime::fetch_all(
                        SqlExec::Tx(tx),
                        "
                        select distinct primary_movie_id
                        from movie_version_links
                        where primary_movie_id = {}
                           or alternate_movie_id = {}
                        order by primary_movie_id asc
                        ",
                        &[
                            SqlArg::Text(movie_id.to_string()),
                            SqlArg::Text(movie_id.to_string()),
                        ],
                    )
                    .await?;
                    let primary_ids = primary_rows
                        .iter()
                        .map(|row| {
                            row.text("primary_movie_id")?
                                .parse::<MovieId>()
                                .map_err(|error| anyhow!("invalid primary_movie_id: {error}"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    if primary_ids.is_empty() {
                        return Ok(0);
                    }

                    let primary_id_placeholders = sql_in_clause(primary_ids.len());
                    let primary_id_args = primary_ids
                        .iter()
                        .map(|primary_id| SqlArg::Text(primary_id.to_string()))
                        .collect::<Vec<_>>();
                    let link_rows = SqlRuntime::fetch_all(
                        SqlExec::Tx(tx),
                        &format!(
                            "
                            select alternate_movie_id, media_source_id
                            from movie_version_links
                            where primary_movie_id in ({primary_id_placeholders})
                            order by primary_movie_id asc, alternate_movie_id asc, media_source_id asc
                            "
                        ),
                        &primary_id_args,
                    )
                    .await?;
                    let source_links = link_rows
                        .iter()
                        .map(|row| {
                            let alternate_id = row
                                .text("alternate_movie_id")?
                                .parse::<MovieId>()
                                .map_err(|error| anyhow!("invalid alternate_movie_id: {error}"))?;
                            let source_id = row
                                .text("media_source_id")?
                                .parse::<MediaSourceId>()
                                .map_err(|error| anyhow!("invalid media_source_id: {error}"))?;
                            Ok((source_id, alternate_id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let restored_sources = u64::try_from(source_links.len())?;
                    for (source_id, alternate_id) in source_links {
                        attach_source_owner_tx(
                            tx,
                            source_id,
                            LibraryItemKind::Movie,
                            alternate_id.to_string(),
                        )
                        .await?;
                    }
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        &format!(
                            "
                            delete from movie_version_links
                            where primary_movie_id in ({primary_id_placeholders})
                            "
                        ),
                        &primary_id_args,
                    )
                    .await?;
                    Ok(restored_sources)
                })
            })
            .await
        })
    }

    fn list_series_page(
        &self,
        root_ids: &[LibraryId],
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SeriesRecord>> {
        if root_ids.is_empty() {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {SERIES_SELECT_COLUMNS}
            from series
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from episodes
                join media_sources
                  on media_sources.owner_kind = 'episode'
                 and media_sources.owner_id = episodes.episode_id
                 and media_sources.availability_status = 'available'
                where episodes.series_id = series.series_id
              )
            order by title asc, series_id asc
            limit {{}} offset {{}}
            "
        );
        let params = completed_root_ids_with_page_params(root_ids, limit, offset);
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_series_sql_row).collect()
        })
    }

    fn list_recent_series(&self, root_ids: &[LibraryId], limit: u32) -> Result<Vec<SeriesRecord>> {
        if root_ids.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {SERIES_SELECT_COLUMNS}
            from series
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from episodes
                join media_sources
                  on media_sources.owner_kind = 'episode'
                 and media_sources.owner_id = episodes.episode_id
                 and media_sources.availability_status = 'available'
                where episodes.series_id = series.series_id
              )
            order by updated_at_ms desc, series_id asc
            limit {{}}
            "
        );
        let mut params = completed_root_ids_only_params(root_ids);
        params.push(SqlArg::I64(i64::from(limit)));
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_series_sql_row).collect()
        })
    }

    fn list_series(&self, root_ids: &[LibraryId]) -> Result<Vec<SeriesRecord>> {
        if root_ids.is_empty() {
            return Ok(Vec::new());
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select
                {SERIES_SELECT_COLUMNS}
            from series
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from episodes
                join media_sources
                  on media_sources.owner_kind = 'episode'
                 and media_sources.owner_id = episodes.episode_id
                 and media_sources.availability_status = 'available'
                where episodes.series_id = series.series_id
              )
            order by title asc, series_id asc
            "
        );
        let params = completed_root_ids_only_params(root_ids);
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_series_sql_row).collect()
        })
    }

    fn count_series(&self, root_ids: &[LibraryId]) -> Result<u64> {
        if root_ids.is_empty() {
            return Ok(0);
        }
        let datastore = self.datastore();
        let in_clause = sql_in_clause(root_ids.len());
        let sql = format!(
            "
            select count(*) as total_count
            from series
            where metadata_complete = {{}}
              and library_root_id in ({in_clause})
              and exists (
                select 1
                from episodes
                join media_sources
                  on media_sources.owner_kind = 'episode'
                 and media_sources.owner_id = episodes.episode_id
                 and media_sources.availability_status = 'available'
                where episodes.series_id = series.series_id
              )
            "
        );
        let params = completed_root_ids_only_params(root_ids);
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(datastore.read_exec(), &sql, &params)
                .await?
                .as_ref()
                .map(|row| row.i64("total_count"))
                .transpose()?
                .unwrap_or(0);
            u64_from_i64(count, "series count")
        })
    }

    fn get_series(&self, series_id: SeriesId) -> Result<Option<SeriesRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move { load_series(datastore.read_exec(), series_id).await })
    }

    fn update_series_metadata(
        &self,
        series_id: SeriesId,
        update: &UpdateSeriesMetadata,
    ) -> Result<Option<SeriesRecord>> {
        let datastore = self.datastore();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_series_metadata", move |tx| {
                let update = update.clone();
                Box::pin(async move { update_series_metadata_tx(tx, series_id, &update).await })
            })
            .await
        })
    }

    fn update_series_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: SeriesId,
        update: &UpdateSeriesMetadata,
    ) -> Result<Option<ActionCommit<SeriesRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_series_metadata_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let update = update.clone();
                    Box::pin(async move {
                        update_series_metadata_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            series_id,
                            &update,
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn update_series_poster_url(
        &self,
        series_id: SeriesId,
        poster_url: Option<&str>,
    ) -> Result<Option<SeriesRecord>> {
        let datastore = self.datastore();
        let poster_url = poster_url.map(str::to_string);
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_series_poster_url", move |tx| {
                let poster_url = poster_url.clone();
                Box::pin(async move {
                    update_series_poster_url_tx(tx, series_id, poster_url.as_deref()).await
                })
            })
            .await
        })
    }

    fn update_series_poster_url_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: SeriesId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<SeriesRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let poster_url = poster_url.map(str::to_string);
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_series_poster_url_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let poster_url = poster_url.clone();
                    Box::pin(async move {
                        update_series_poster_url_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            series_id,
                            poster_url.as_deref(),
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn list_seasons_for_series(&self, series_id: SeriesId) -> Result<Vec<SeasonRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select
                season_id,
                series_id,
                season_number,
                title,
                created_at_ms,
                updated_at_ms
            from seasons
            where series_id = {}
            order by season_number asc, season_id asc
            ",
                &[SqlArg::Text(series_id.to_string())],
            )
            .await?;
            rows.iter().map(map_season_sql_row).collect()
        })
    }

    fn get_season(&self, season_id: SeasonId) -> Result<Option<SeasonRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move { load_season(datastore.read_exec(), season_id).await })
    }

    fn update_season_metadata(
        &self,
        season_id: SeasonId,
        update: &UpdateSeasonMetadata,
    ) -> Result<Option<SeasonRecord>> {
        let datastore = self.datastore();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_season_metadata", move |tx| {
                let update = update.clone();
                Box::pin(async move { update_season_metadata_tx(tx, season_id, &update).await })
            })
            .await
        })
    }

    fn update_season_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        season_id: SeasonId,
        update: &UpdateSeasonMetadata,
    ) -> Result<Option<ActionCommit<SeasonRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_season_metadata_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let update = update.clone();
                    Box::pin(async move {
                        update_season_metadata_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            season_id,
                            &update,
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn list_episodes_for_series(&self, series_id: SeriesId) -> Result<Vec<EpisodeRecord>> {
        let datastore = self.datastore();
        let sql = format!(
            "
                select
                    {EPISODE_SELECT_COLUMNS}
                from episodes
                where series_id = {{}}
                  and metadata_complete = {{}}
                  and exists (
                    select 1
                    from media_sources
                    where owner_kind = 'episode'
                      and owner_id = episodes.episode_id
                      and availability_status = 'available'
                  )
                order by season_id asc, episode_number asc, episode_id asc
                "
        );
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                &sql,
                &[SqlArg::Text(series_id.to_string()), SqlArg::Bool(true)],
            )
            .await?;
            rows.iter().map(map_episode_sql_row).collect()
        })
    }

    fn get_episode(&self, episode_id: EpisodeId) -> Result<Option<EpisodeRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move { load_episode(datastore.read_exec(), episode_id).await })
    }

    fn update_episode_metadata(
        &self,
        episode_id: EpisodeId,
        update: &UpdateEpisodeMetadata,
    ) -> Result<Option<EpisodeRecord>> {
        let datastore = self.datastore();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_episode_metadata", move |tx| {
                let update = update.clone();
                Box::pin(async move { update_episode_metadata_tx(tx, episode_id, &update).await })
            })
            .await
        })
    }

    fn update_episode_metadata_with_event(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        episode_id: EpisodeId,
        update: &UpdateEpisodeMetadata,
    ) -> Result<Option<ActionCommit<EpisodeRecord>>> {
        let datastore = self.datastore();
        let action_context = action_context.clone();
        let update = update.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "update_episode_metadata_with_event",
                move |tx| {
                    let action_context = action_context.clone();
                    let audit_actor = audit_actor.clone();
                    let update = update.clone();
                    Box::pin(async move {
                        update_episode_metadata_with_event_tx(
                            tx,
                            &action_context,
                            audit_actor,
                            episode_id,
                            &update,
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    fn list_media_sources_for_series(
        &self,
        series_id: SeriesId,
    ) -> Result<Vec<MediaSourceRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select
                media_source_id,
                library_root_id,
                owner_kind,
                owner_id,
                absolute_path,
                relative_path,
                display_name,
                file_size_bytes,
                modified_at_ms,
                source_signature_scheme,
                source_signature_value,
                file_signature,
                availability_status,
                probe_status,
                probe_error,
                technical_details_json,
                created_at_ms,
                updated_at_ms,
                last_seen_at_ms,
                unavailable_at_ms
            from media_sources
            where owner_kind = 'episode'
              and owner_id in (select episode_id from episodes where series_id = {})
              and availability_status = 'available'
            order by created_at_ms asc, media_source_id asc
            ",
                &[SqlArg::Text(series_id.to_string())],
            )
            .await?;
            rows.iter().map(map_media_source_sql_row).collect()
        })
    }

    fn list_episode_external_refs_for_series(&self, series_id: SeriesId) -> Result<Vec<MetadataExternalRefRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(),
                "select owner_kind, owner_id, namespace, value from metadata_external_refs
                 where owner_kind = 'episode' and owner_id in (select episode_id from episodes where series_id = {})
                 order by owner_id, namespace",
                &[SqlArg::Text(series_id.to_string())]).await?;
            rows.iter().map(map_metadata_external_ref_sql_row).collect()
        })
    }

    fn list_media_sources_for_episode(
        &self,
        episode_id: EpisodeId,
    ) -> Result<Vec<MediaSourceRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select
                media_source_id,
                library_root_id,
                owner_kind,
                owner_id,
                absolute_path,
                relative_path,
                display_name,
                file_size_bytes,
                modified_at_ms,
                source_signature_scheme,
                source_signature_value,
                file_signature,
                availability_status,
                probe_status,
                probe_error,
                technical_details_json,
                created_at_ms,
                updated_at_ms,
                last_seen_at_ms,
                unavailable_at_ms
            from media_sources
            where owner_kind = 'episode'
              and owner_id = {}
              and availability_status = 'available'
            order by created_at_ms asc, media_source_id asc
            ",
                &[SqlArg::Text(episode_id.to_string())],
            )
            .await?;
            rows.iter().map(map_media_source_sql_row).collect()
        })
    }

    fn list_external_refs_for_owner(
        &self,
        owner_kind: LibraryItemKind,
        owner_id: &str,
    ) -> Result<Vec<MetadataExternalRefRecord>> {
        let datastore = self.datastore();
        let owner_id = owner_id.to_string();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select owner_kind, owner_id, namespace, value
            from metadata_external_refs
            where owner_kind = {} and owner_id = {}
            order by namespace asc
            ",
                &[
                    SqlArg::Text(owner_kind.as_str().to_string()),
                    SqlArg::Text(owner_id),
                ],
            )
            .await?;
            rows.iter().map(map_metadata_external_ref_sql_row).collect()
        })
    }

    fn list_root_ids_for_external_ref(
        &self,
        owner_kind: LibraryItemKind,
        namespace: &str,
        value: &str,
    ) -> Result<Vec<LibraryId>> {
        let datastore = self.datastore();
        let namespace = namespace.trim().to_string();
        let value = value.trim().to_string();
        wait_for_sql(async move {
            let sql = match owner_kind {
                LibraryItemKind::Movie => {
                    "
            select distinct movies.library_root_id as library_root_id
            from metadata_external_refs refs
            inner join movies
              on movies.movie_id = refs.owner_id
            where refs.owner_kind = {}
              and refs.namespace = {}
              and refs.value = {}
            order by library_root_id asc
            "
                }
                LibraryItemKind::Series => {
                    "
            select distinct series.library_root_id as library_root_id
            from metadata_external_refs refs
            inner join series
              on series.series_id = refs.owner_id
            where refs.owner_kind = {}
              and refs.namespace = {}
              and refs.value = {}
            order by library_root_id asc
            "
                }
                LibraryItemKind::Season => {
                    "
            select distinct series.library_root_id as library_root_id
            from metadata_external_refs refs
            inner join seasons
              on seasons.season_id = refs.owner_id
            inner join series
              on series.series_id = seasons.series_id
            where refs.owner_kind = {}
              and refs.namespace = {}
              and refs.value = {}
            order by library_root_id asc
            "
                }
                LibraryItemKind::Episode => {
                    "
            select distinct series.library_root_id as library_root_id
            from metadata_external_refs refs
            inner join episodes
              on episodes.episode_id = refs.owner_id
            inner join series
              on series.series_id = episodes.series_id
            where refs.owner_kind = {}
              and refs.namespace = {}
              and refs.value = {}
            order by library_root_id asc
            "
                }
            };
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                sql,
                &[
                    SqlArg::Text(owner_kind.as_str().to_string()),
                    SqlArg::Text(namespace),
                    SqlArg::Text(value),
                ],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    let raw = row.text("library_root_id")?;
                    raw.parse()
                        .map_err(|error| anyhow!("invalid library_root_id `{raw}`: {error}"))
                })
                .collect()
        })
    }

    fn reconcile_root_scan(
        &self,
        root: &LibraryRootRecord,
        scanned_files: &[ScannedMediaFile],
        scan_complete: bool,
    ) -> Result<LibraryScanReport> {
        let datastore = self.datastore();
        let root = root.clone();
        let scanned_files = scanned_files.to_vec();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "reconcile_root_scan", move |tx| {
                let root = root.clone();
                let scanned_files = scanned_files.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    let existing_sources = load_sources_for_root_tx(tx, root.id).await?;
                    let mut existing_by_path = HashMap::new();
                    let mut existing_by_signature: HashMap<String, Vec<usize>> = HashMap::new();
                    for (index, source) in existing_sources.iter().enumerate() {
                        existing_by_path.insert(source.path.clone(), index);
                        existing_by_signature
                            .entry(record_source_signature_key(source))
                            .or_default()
                            .push(index);
                    }

                    // Reserve existing paths before considering signature-based moves. A copy may
                    // sort before its original; it must not take the original source identity.
                    let present_paths: HashSet<&str> = scanned_files
                        .iter()
                        .map(|file| file.absolute_path.as_str())
                        .collect();
                    let mut matched = vec![false; existing_sources.len()];
                    let mut report = LibraryScanReport {
                        root_id: root.id,
                        discovered_sources: 0,
                        moved_sources: 0,
                        changed_sources: 0,
                        unavailable_sources: 0,
                        unchanged_sources: 0,
                        pending_probe_sources: 0,
                        ambiguous_move_fallbacks_attempted: 0,
                        ambiguous_move_fallbacks_resolved: 0,
                    };
                    let mut unresolved_new = Vec::new();
                    let mut ambiguous_matches = Vec::new();

                    for (scanned_index, scanned) in scanned_files.iter().enumerate() {
                        if let Some(&index) = existing_by_path.get(&scanned.absolute_path) {
                            matched[index] = true;
                            let source = &existing_sources[index];
                            if source.source_signature_scheme == scanned.source_signature_scheme
                                && source.source_signature_value == scanned.source_signature_value
                            {
                                update_seen_source_tx(tx, source.id, scanned, now_ms, false)
                                    .await?;
                                report.unchanged_sources += 1;
                                // A probe interrupted by a restart leaves the source pending
                                // with an unchanged signature; it still needs a probe pass.
                                if source_needs_probe(source) {
                                    report.pending_probe_sources += 1;
                                }
                            } else {
                                update_changed_source_tx(tx, source.id, scanned, now_ms).await?;
                                report.changed_sources += 1;
                                report.pending_probe_sources += 1;
                            }
                            continue;
                        }

                        if !scan_complete {
                            unresolved_new.push(scanned_index);
                            continue;
                        }

                        let matching_indices = existing_by_signature
                            .get(&scanned_source_signature_key(scanned))
                            .map(|indices| {
                                indices
                                    .iter()
                                    .copied()
                                    .filter(|index| !matched[*index])
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();

                        match matching_indices.len() {
                            0 => unresolved_new.push(scanned_index),
                            1 if present_paths
                                .contains(existing_sources[matching_indices[0]].path.as_str()) =>
                            {
                                unresolved_new.push(scanned_index);
                            }
                            1 => {
                                let index = matching_indices[0];
                                matched[index] = true;
                                update_seen_source_tx(
                                    tx,
                                    existing_sources[index].id,
                                    scanned,
                                    now_ms,
                                    true,
                                )
                                .await?;
                                report.moved_sources += 1;
                                if source_needs_probe(&existing_sources[index]) {
                                    report.pending_probe_sources += 1;
                                }
                            }
                            _ => ambiguous_matches.push((scanned_index, matching_indices)),
                        }
                    }

                    let mut fingerprint_cache = HashMap::new();
                    for (scanned_index, candidate_indices) in ambiguous_matches {
                        report.ambiguous_move_fallbacks_attempted += 1;
                        let Some(scanned_fingerprint) =
                            deep_fingerprint_for_scanned(&scanned_files[scanned_index])
                        else {
                            unresolved_new.push(scanned_index);
                            continue;
                        };
                        let matches = candidate_indices
                            .into_iter()
                            .filter(|index| !matched[*index])
                            .filter(|index| {
                                let candidate_id = existing_sources[*index].id;
                                let fingerprint =
                                    fingerprint_cache.entry(candidate_id).or_insert_with(|| {
                                        deep_fingerprint_for_record(&existing_sources[*index])
                                    });
                                fingerprint
                                    .as_ref()
                                    .is_some_and(|value| value == &scanned_fingerprint)
                            })
                            .collect::<Vec<_>>();

                        if matches.len() == 1 {
                            let index = matches[0];
                            matched[index] = true;
                            update_seen_source_tx(
                                tx,
                                existing_sources[index].id,
                                &scanned_files[scanned_index],
                                now_ms,
                                true,
                            )
                            .await?;
                            report.moved_sources += 1;
                            report.ambiguous_move_fallbacks_resolved += 1;
                            if source_needs_probe(&existing_sources[index]) {
                                report.pending_probe_sources += 1;
                            }
                        } else {
                            unresolved_new.push(scanned_index);
                        }
                    }

                    unresolved_new.sort_unstable();
                    unresolved_new.dedup();
                    for scanned_index in unresolved_new {
                        let scanned = &scanned_files[scanned_index];
                        insert_new_source_tx(tx, root.id, scanned, now_ms).await?;
                        report.discovered_sources += 1;
                        report.pending_probe_sources += 1;
                    }

                    for (index, source) in existing_sources.iter().enumerate() {
                        if !scan_complete
                            || matched[index]
                            || source.availability == MediaSourceAvailability::Unavailable
                        {
                            continue;
                        }
                        mark_source_unavailable_tx(tx, source.id, now_ms).await?;
                        report.unavailable_sources += 1;
                    }

                    Ok(report)
                })
            })
            .await
        })
    }

    fn list_pending_probe_sources(&self, limit: u32) -> Result<Vec<MediaSourceRecord>> {
        let datastore = self.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
            select
                media_source_id,
                library_root_id,
                owner_kind,
                owner_id,
                absolute_path,
                relative_path,
                display_name,
                file_size_bytes,
                modified_at_ms,
                source_signature_scheme,
                source_signature_value,
                file_signature,
                availability_status,
                probe_status,
                probe_error,
                technical_details_json,
                created_at_ms,
                updated_at_ms,
                last_seen_at_ms,
                unavailable_at_ms
            from media_sources
            where availability_status = 'available'
              and probe_status = 'pending'
              and library_root_id in (select library_root_id from library_roots where enabled = {})
            order by updated_at_ms asc, media_source_id asc
            limit {}
            ",
                &[SqlArg::Bool(true), SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(map_media_source_sql_row).collect()
        })
    }

    fn apply_probe_success(
        &self,
        media_source_id: MediaSourceId,
        technical_details: &MediaSourceTechnicalDetails,
    ) -> Result<MediaSourceRecord> {
        let datastore = self.datastore();
        let technical_details = technical_details.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "apply_probe_success", move |tx| {
                let technical_details = technical_details.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update media_sources
                        set probe_status = 'ready',
                            probe_error = null,
                            technical_details_json = {},
                            duration_ms = {},
                            container = {},
                            video_codec = {},
                            video_profile = {},
                            video_level = {},
                            video_bit_depth = {},
                            video_chroma_subsampling = {},
                            width = {},
                            height = {},
                            frame_rate = {},
                            bitrate_bps = {},
                            audio_tracks_json = {},
                            subtitle_tracks_json = {},
                            updated_at_ms = {}
                        where media_source_id = {}
                        ",
                        &[
                            SqlArg::Text(serde_json::to_string(&technical_details)?),
                            SqlArg::OptI64(
                                technical_details
                                    .duration_ms
                                    .map(|value| i64_from_u64(value, "duration_ms"))
                                    .transpose()?,
                            ),
                            SqlArg::OptText(technical_details.container.clone()),
                            SqlArg::OptText(technical_details.video_codec.clone()),
                            SqlArg::OptText(technical_details.video_profile.clone()),
                            SqlArg::OptText(technical_details.video_level.clone()),
                            SqlArg::OptI64(technical_details.video_bit_depth.map(i64::from)),
                            SqlArg::OptText(technical_details.video_chroma_subsampling.clone()),
                            SqlArg::OptI64(technical_details.width.map(i64::from)),
                            SqlArg::OptI64(technical_details.height.map(i64::from)),
                            SqlArg::OptF64(technical_details.frame_rate),
                            SqlArg::OptI64(
                                technical_details
                                    .bitrate_bps
                                    .map(|value| i64_from_u64(value, "bitrate_bps"))
                                    .transpose()?,
                            ),
                            SqlArg::Text(serde_json::to_string(&technical_details.audio_tracks)?),
                            SqlArg::Text(serde_json::to_string(
                                &technical_details.subtitle_tracks,
                            )?),
                            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                            SqlArg::Text(media_source_id.to_string()),
                        ],
                    )
                    .await?;
                    load_source(SqlExec::Tx(tx), media_source_id)
                        .await?
                        .ok_or_else(|| anyhow!("media source not found after successful probe"))
                })
            })
            .await
        })
    }

    fn apply_probe_failure(
        &self,
        media_source_id: MediaSourceId,
        error_message: &str,
    ) -> Result<MediaSourceRecord> {
        let datastore = self.datastore();
        let error_message = error_message.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "apply_probe_failure", move |tx| {
                let error_message = error_message.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update media_sources
                        set probe_status = 'failed',
                            probe_error = {},
                            updated_at_ms = {}
                        where media_source_id = {}
                        ",
                        &[
                            SqlArg::Text(error_message),
                            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                            SqlArg::Text(media_source_id.to_string()),
                        ],
                    )
                    .await?;
                    load_source(SqlExec::Tx(tx), media_source_id)
                        .await?
                        .ok_or_else(|| anyhow!("media source not found after failed probe"))
                })
            })
            .await
        })
    }
}

fn ingest_candidates_runtime_select() -> String {
    LIST_INGEST_CANDIDATES.to_string()
}

fn append_ingest_candidates_where_clause(
    sql: &mut String,
    params: &mut Vec<SqlArg>,
    root_id: Option<LibraryId>,
    filter: &IngestCandidateFilter,
) {
    let mut conditions = Vec::new();

    if let Some(root_id) = root_id {
        conditions.push("c.library_root_id = {}".to_string());
        params.push(SqlArg::Text(root_id.to_string()));
    }

    if let Some(ingest_status) = filter.ingest_status {
        conditions.push("c.ingest_status = {}".to_string());
        params.push(SqlArg::Text(ingest_status.as_str().to_string()));
    }

    if let Some(metadata_status) = filter.metadata_status {
        conditions.push("c.metadata_status = {}".to_string());
        params.push(SqlArg::Text(metadata_status.as_str().to_string()));
    }

    if let Some(probe_status) = filter.probe_status {
        conditions.push("s.probe_status = {}".to_string());
        params.push(SqlArg::Text(probe_status.as_str().to_string()));
    }

    if let Some(availability) = filter.availability {
        conditions.push("s.availability_status = {}".to_string());
        params.push(SqlArg::Text(availability.as_str().to_string()));
    }

    if let Some(search) = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let pattern = format!("%{}%", escape_like_pattern(search));
        params.push(SqlArg::Text(pattern.clone()));
        params.push(SqlArg::Text(pattern));
        conditions.push(
            "(lower(s.display_name) like lower({}) escape '\\' \
              or lower(s.relative_path) like lower({}) escape '\\')"
                .to_string(),
        );
    }

    if !conditions.is_empty() {
        sql.push_str(" where ");
        sql.push_str(&conditions.join(" and "));
    }
}

fn escape_like_pattern(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn sql_in_clause(values_len: usize) -> String {
    std::iter::repeat("{}")
        .take(values_len)
        .collect::<Vec<_>>()
        .join(", ")
}

async fn refs_locked_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
) -> Result<bool> {
    let title_override = load_override(SqlExec::Tx(tx), owner_kind, owner_id).await?;
    Ok(title_override.locked.contains(&LockedField::ExternalRefs))
}

async fn text_column_values(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    sql: &str,
    args: &[SqlArg],
    column: &str,
) -> Result<Vec<String>> {
    let rows = SqlRuntime::fetch_all(SqlExec::Tx(tx), sql, args).await?;
    rows.iter().map(|row| row.text(column)).collect()
}

async fn delete_owner_projection_rows(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    owner_kind: &str,
    owner_ids: &[String],
) -> Result<()> {
    if owner_ids.is_empty() {
        return Ok(());
    }

    let id_placeholders = sql_in_clause(owner_ids.len());
    let mut args = Vec::with_capacity(owner_ids.len() + 1);
    args.push(SqlArg::Text(owner_kind.to_string()));
    args.extend(owner_ids.iter().cloned().map(SqlArg::Text));

    for table in [
        "title_metadata_overrides",
        "title_credits",
        "title_credit_state",
    ] {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            &format!(
                "delete from {table} where owner_kind = {{}} and owner_id in ({id_placeholders})"
            ),
            &args,
        )
        .await?;
    }
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        &format!(
            "delete from metadata_external_refs where owner_kind = {{}} and owner_id in ({id_placeholders})"
        ),
        &args,
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        &format!(
            "delete from search_documents where owner_kind = {{}} and resource_id in ({id_placeholders})"
        ),
        &args,
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        &format!(
            "delete from user_item_data where item_kind = {{}} and item_id in ({id_placeholders})"
        ),
        &args,
    )
    .await?;

    Ok(())
}

fn root_ids_only_params(root_ids: &[LibraryId]) -> Vec<SqlArg> {
    root_ids
        .iter()
        .map(|root_id| SqlArg::Text(root_id.to_string()))
        .collect()
}

fn completed_root_ids_only_params(root_ids: &[LibraryId]) -> Vec<SqlArg> {
    let mut params = vec![SqlArg::Bool(true)];
    params.extend(root_ids_only_params(root_ids));
    params
}

fn completed_root_ids_with_page_params(
    root_ids: &[LibraryId],
    limit: u32,
    offset: u32,
) -> Vec<SqlArg> {
    let mut params = completed_root_ids_only_params(root_ids);
    params.push(SqlArg::I64(i64::from(limit)));
    params.push(SqlArg::I64(i64::from(offset)));
    params
}

fn source_needs_probe(source: &MediaSourceRecord) -> bool {
    source.probe_status == volt_model::library::MediaSourceProbeStatus::Pending
}
