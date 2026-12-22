use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{EpisodeId, LibraryId, MediaSourceId, MovieId};
use volt_model::player::{PlayerMediaAudio, PlayerMediaInfo, PlayerMediaSubtitle};
use volt_model::library::{
    IngestCandidateSummary, LibraryItemKind, MediaSourceSummary,
    MediaSourceTechnicalDetails, MetadataExternalRef, resolution_label,
};

use crate::audit::model::{ActionCommit, ActionContext, AuditActorRef};
use crate::config::AppConfig;
use crate::library::commands::{
    AddLibraryRoot, AddLibraryRootPath, AddLibraryRootPathOutcome, RemoveLibraryRoot,
    RemoveLibraryRootPath, RemoveLibraryRootPathOutcome, RenameLibraryRoot,
    RenameLibraryRootOutcome, UpdateEpisodeMetadata, UpdateLibraryRootCollectionType,
    UpdateLibraryRootCollectionTypeOutcome, UpdateLibraryRootEnabled,
    UpdateLibraryRootEnabledOutcome, UpdateLibraryRootPath, UpdateLibraryRootPathOutcome,
    UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use crate::library::model::{
    EpisodeDetail, IngestCandidateConnection, IngestCandidateFilter, IngestCandidatesPage,
    LibraryBrowsePage, LibraryRoot, LibraryScanReport, LibraryWalkProgress, LibraryWalkSummary,
    MediaProbeReport, MovieConnection, MovieDetail, ScannedMediaFile, SeasonDetail,
    SeriesConnection, SeriesDetail,
};
use crate::library::probe::ffprobe::FfprobeMediaSourceProber;
use crate::library::probe::port::{MediaSourceProber, MediaToolMissing};
use crate::library::record::IngestCandidateWithSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::library::scanner::filesystem::LocalFilesystemScanner;
use crate::library::scanner::port::{LibraryScanSink, LibraryScanner};
use crate::media_runtime::probe::MediaProbeBackend;
use crate::media_runtime::service::MediaRuntimeService;
use crate::parallel::map_concurrently;

/// Reading a file's details is mostly waiting for the disk or a network share.
const PROBES_AT_ONCE: usize = 4;

/// Games libraries were removed along with the bundled emulator (Dec 2026).
/// Libraries already saved with this type stay in the database so the owner's
/// settings and files are untouched, but they are never scanned or shown in the
/// player. The removed code is in volt-media/volt-media-player PR #5.
pub const RETIRED_GAMES_COLLECTION_TYPE: &str = "games";

#[derive(Debug, Clone)]
pub struct LibraryService<R, S = LocalFilesystemScanner, P = FfprobeMediaSourceProber> {
    repository: R,
    scanner: S,
    pub(crate) music: Arc<crate::app::music::MusicCatalog>,
    pub(crate) books: Arc<crate::books::catalog::BookCatalog>,
    prober: P,
    content_filter: crate::library::content_filter::ContentFilter,
}

pub trait LibraryScanObserver {
    fn on_progress(&mut self, progress: &LibraryWalkProgress) -> Result<()>;

    fn on_reconciling(&mut self, _root: LibraryId, _summary: &LibraryWalkSummary) -> Result<()> {
        Ok(())
    }

    fn is_cancel_requested(&mut self) -> Result<bool> {
        Ok(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryScanExecutionReport {
    pub report: LibraryScanReport,
    pub walk_summary: LibraryWalkSummary,
}

pub type DefaultLibraryService<R> =
    LibraryService<R, LocalFilesystemScanner, Arc<dyn MediaProbeBackend>>;

impl<R> LibraryService<R, LocalFilesystemScanner, FfprobeMediaSourceProber>
where
    R: LibraryRepository,
{
    pub fn with_default_ports(repository: R, config: &AppConfig) -> Self {
        Self {
            music: Default::default(),
            books: Default::default(),
            content_filter: Default::default(),
            repository,
            scanner: LocalFilesystemScanner,
            prober: FfprobeMediaSourceProber::with_timeout(
                config.media_ffprobe_path.clone(),
                Duration::from_secs(config.media_ffprobe_timeout_secs),
            ),
        }
    }
}

impl<R> LibraryService<R, LocalFilesystemScanner, Arc<dyn MediaProbeBackend>>
where
    R: LibraryRepository,
{
    pub fn with_media_runtime(repository: R, media_runtime: &MediaRuntimeService) -> Self {
        Self {
            music: Default::default(),
            books: Default::default(),
            content_filter: Default::default(),
            repository,
            scanner: LocalFilesystemScanner,
            prober: media_runtime.probe_backend(),
        }
    }
}

impl<R, S, P> LibraryService<R, S, P>
where
    R: LibraryRepository,
    S: LibraryScanner,
    P: MediaSourceProber,
{
    pub fn new(repository: R, scanner: S, prober: P) -> Self {
        Self {
            music: Default::default(),
            books: Default::default(),
            content_filter: Default::default(),
            repository,
            scanner,
            prober,
        }
    }

    pub fn with_content_filter(mut self, filter: crate::library::content_filter::ContentFilter) -> Self { self.content_filter=filter; self }
    pub fn content_allowed(&self, poster: Option<&str>)->bool {self.content_filter.allows(poster)}
    pub fn is_age_restricted(&self)->bool {!self.content_filter.rule.unrestricted()}
    pub fn visible_movies(&self, roots:&[LibraryId])->Result<Vec<crate::library::record::MovieRecord>> {
        Ok(self.repository.list_movies(roots)?.into_iter().filter(|m|self.content_allowed(m.poster_url.as_deref())).collect())
    }
    pub fn visible_series(&self, roots:&[LibraryId])->Result<Vec<crate::library::record::SeriesRecord>> {
        Ok(self.repository.list_series(roots)?.into_iter().filter(|m|self.content_allowed(m.poster_url.as_deref())).collect())
    }
    pub fn roots(&self) -> Result<Vec<LibraryRoot>> {
        self.repository.list_roots().map(|records| {
            records
                .into_iter()
                .map(|record| LibraryRoot {
                    id: record.id,
                    name: record.name,
                    path: record.path,
                    collection_type: record.collection_type,
                    enabled: record.enabled,
                })
                .collect()
        })
    }

    pub fn root_paths(&self, root_id: LibraryId) -> Result<Vec<String>> {
        let paths = self.repository.list_root_paths(root_id)?;
        if paths.is_empty()
            && let Some(root) = self.repository.get_root(root_id)?
        {
            return Ok(vec![root.path]);
        }
        Ok(paths)
    }

    pub fn configure_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        mut command: crate::library::commands::ConfigureLibraryRoot,
    ) -> Result<ActionCommit<LibraryRoot>> {
        command.name = command.name.trim().to_string();
        if command.name.is_empty() || command.paths.is_empty() {
            bail!("a library requires a name and at least one folder");
        }
        let saved_paths = command.id.map(|id| self.root_paths(id)).transpose()?.unwrap_or_default();
        let mut paths = Vec::with_capacity(command.paths.len());
        for input in &command.paths {
            let input = input.trim();
            let path = if saved_paths.iter().any(|saved| saved == input) {
                input.to_owned()
            } else {
                let input = Path::new(input);
                if !input.is_absolute() {
                    bail!("library folder paths must be absolute");
                }
                let path = fs::canonicalize(input).map_err(|error| {
                    anyhow!("cannot open library folder {}: {error}", input.display())
                })?;
                if !path.is_dir() {
                    bail!("library path is not a directory: {}", path.display());
                }
                path.to_string_lossy().into_owned()
            };
            if paths.contains(&path) {
                bail!("duplicate library folder: {path}");
            }
            paths.push(path);
        }
        command.paths = paths;
        command.collection_type = command
            .collection_type
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty());
        self.repository
            .configure_root(action_context, audit_actor, command)
    }

    pub fn remove_root_by_id(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        id: LibraryId,
    ) -> Result<Option<ActionCommit<LibraryRoot>>> {
        self.repository
            .remove_root_by_id(action_context, audit_actor, id)
    }

    pub fn add_root(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: AddLibraryRoot,
    ) -> Result<ActionCommit<LibraryRoot>> {
        let name = command.name.trim().to_string();
        let path = command.path.trim().to_string();
        let collection_type = command
            .collection_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);

        if name.is_empty() {
            bail!("library root name cannot be empty");
        }

        if path.is_empty() {
            bail!("library root path cannot be empty");
        }

        if !Path::new(&path).is_absolute() {
            bail!("library root path must be absolute");
        }

        let canonical_path = fs::canonicalize(&path)
            .map_err(|error| anyhow!("library root path must exist and be accessible: {error}"))?;

        self.repository
            .add_root(
                action_context,
                audit_actor,
                AddLibraryRoot {
                    name,
                    path: canonical_path.to_string_lossy().into_owned(),
                    collection_type,
                },
            )
            .map(|commit| ActionCommit {
                value: commit.value,
                primary_event: commit.primary_event,
                secondary_events: commit.secondary_events,
            })
    }

    pub fn add_root_path_by_name(
        &self,
        command: AddLibraryRootPath,
    ) -> Result<AddLibraryRootPathOutcome> {
        let name = command.name.trim().to_string();
        let path = command.path.trim().to_string();
        if name.is_empty() {
            bail!("library root name cannot be empty");
        }
        if path.is_empty() {
            bail!("library root path cannot be empty");
        }

        let canonical_path = fs::canonicalize(&path)
            .map_err(|error| anyhow!("library root path must exist and be accessible: {error}"))?;

        self.repository.add_root_path_by_name(AddLibraryRootPath {
            name,
            path: canonical_path.to_string_lossy().into_owned(),
        })
    }

    pub fn remove_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRoot,
    ) -> Result<Option<ActionCommit<LibraryRoot>>> {
        let name = command.name.trim().to_string();
        if name.is_empty() {
            bail!("library root name cannot be empty");
        }

        self.repository
            .remove_root_by_name(action_context, audit_actor, RemoveLibraryRoot { name })
            .map(|commit| {
                commit.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn remove_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RemoveLibraryRootPath,
    ) -> Result<RemoveLibraryRootPathOutcome<ActionCommit<LibraryRoot>>> {
        let name = command.name.trim().to_string();
        let path = command.path.trim().to_string();
        if name.is_empty() {
            bail!("library root name cannot be empty");
        }
        if path.is_empty() {
            bail!("library root path cannot be empty");
        }

        let path = fs::canonicalize(&path)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or(path);

        self.repository
            .remove_root_path_by_name(
                action_context,
                audit_actor,
                RemoveLibraryRootPath { name, path },
            )
            .map(|outcome| {
                outcome.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn rename_root_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: RenameLibraryRoot,
    ) -> Result<RenameLibraryRootOutcome<ActionCommit<LibraryRoot>>> {
        let name = command.name.trim().to_string();
        let new_name = command.new_name.trim().to_string();
        if name.is_empty() {
            bail!("library root name cannot be empty");
        }
        if new_name.is_empty() {
            bail!("library root new name cannot be empty");
        }

        self.repository
            .rename_root_by_name(
                action_context,
                audit_actor,
                RenameLibraryRoot { name, new_name },
            )
            .map(|outcome| {
                outcome.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn update_root_path_by_name(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootPath,
    ) -> Result<UpdateLibraryRootPathOutcome<ActionCommit<LibraryRoot>>> {
        let name = command.name.trim().to_string();
        let path = command.path.trim().to_string();
        if name.is_empty() {
            bail!("library root name cannot be empty");
        }
        if path.is_empty() {
            bail!("library root path cannot be empty");
        }

        let canonical_path = fs::canonicalize(&path)
            .map_err(|error| anyhow!("library root path must exist and be accessible: {error}"))?;

        self.repository
            .update_root_path_by_name(
                action_context,
                audit_actor,
                UpdateLibraryRootPath {
                    name,
                    path: canonical_path.to_string_lossy().into_owned(),
                },
            )
            .map(|outcome| {
                outcome.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn update_root_collection_type(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootCollectionType,
    ) -> Result<UpdateLibraryRootCollectionTypeOutcome<ActionCommit<LibraryRoot>>> {
        let collection_type = command
            .collection_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);

        self.repository
            .update_root_collection_type(
                action_context,
                audit_actor,
                UpdateLibraryRootCollectionType {
                    root_id: command.root_id,
                    collection_type,
                },
            )
            .map(|outcome| {
                outcome.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn update_root_enabled(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateLibraryRootEnabled,
    ) -> Result<UpdateLibraryRootEnabledOutcome<ActionCommit<LibraryRoot>>> {
        self.repository
            .update_root_enabled(action_context, audit_actor, command)
            .map(|outcome| {
                outcome.map(|commit| ActionCommit {
                    value: commit.value,
                    primary_event: commit.primary_event,
                    secondary_events: commit.secondary_events,
                })
            })
    }

    pub fn ingest_candidates(
        &self,
        root_id: Option<LibraryId>,
    ) -> Result<Vec<IngestCandidateSummary>> {
        self.repository
            .list_ingest_candidates(root_id)
            .map(|records| {
                records
                    .into_iter()
                    .map(candidate_summary_from_record)
                    .collect()
            })
    }

    pub fn ingest_candidates_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<Vec<IngestCandidateSummary>> {
        filter.validate()?;
        self.repository
            .list_ingest_candidates_filtered(root_id, filter)
            .map(|records| {
                records
                    .into_iter()
                    .map(candidate_summary_from_record)
                    .collect()
            })
    }

    pub fn ingest_candidates_page(
        &self,
        root_id: Option<LibraryId>,
        page: IngestCandidatesPage,
    ) -> Result<IngestCandidateConnection> {
        self.ingest_candidates_page_filtered(root_id, &IngestCandidateFilter::default(), page)
    }

    pub fn ingest_candidates_page_filtered(
        &self,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
        page: IngestCandidatesPage,
    ) -> Result<IngestCandidateConnection> {
        filter.validate()?;
        let nodes = self
            .repository
            .list_ingest_candidates_page_filtered(root_id, filter, page.limit, page.offset)?
            .into_iter()
            .map(candidate_summary_from_record)
            .collect();
        let total_count = self
            .repository
            .count_ingest_candidates_filtered(root_id, filter)?;
        Ok(IngestCandidateConnection { nodes, total_count })
    }

    pub fn scan_root(&self, root_id: LibraryId) -> Result<LibraryScanReport> {
        let mut observer = NoopLibraryScanObserver;
        Ok(self.scan_root_with_observer(root_id, &mut observer)?.report)
    }

    pub fn scan_root_with_observer<O>(
        &self,
        root_id: LibraryId,
        observer: &mut O,
    ) -> Result<LibraryScanExecutionReport>
    where
        O: LibraryScanObserver,
    {
        let root = self
            .repository
            .get_root(root_id)?
            .ok_or_else(|| anyhow!("library root not found"))?;
        let paths = self.root_paths(root.id)?;
        if root.collection_type.as_deref() == Some("music") {
            return self.music.refresh(root.id, &paths, observer);
        }
        if root.collection_type.as_deref() == Some(crate::books::COLLECTION_TYPE) {
            return self.books.refresh(root.id, &paths, observer);
        }
        if root.collection_type.as_deref() == Some(RETIRED_GAMES_COLLECTION_TYPE) {
            // Never walk the owner's game files as if they were videos.
            return Ok(LibraryScanExecutionReport {
                report: LibraryScanReport {
                    root_id: root.id,
                    discovered_sources: 0,
                    unchanged_sources: 0,
                    unavailable_sources: 0,
                    changed_sources: 0,
                    moved_sources: 0,
                    pending_probe_sources: 0,
                    ambiguous_move_fallbacks_attempted: 0,
                    ambiguous_move_fallbacks_resolved: 0,
                },
                walk_summary: LibraryWalkSummary::default(),
            });
        }
        let mut sink = CollectingLibraryScanSink::new(observer);
        for path in paths {
            let summary = self.scanner.walk_root(
                &LibraryRoot {
                    id: root.id,
                    name: root.name.clone(),
                    path,
                    collection_type: root.collection_type.clone(),
                    enabled: root.enabled,
                },
                &mut sink,
            )?;
            let walk_summary = &mut sink.completed_paths;
            walk_summary.directories_visited += summary.directories_visited;
            walk_summary.files_examined += summary.files_examined;
            walk_summary.candidates_accepted += summary.candidates_accepted;
            walk_summary.items_ignored += summary.items_ignored;
            walk_summary.unreadable_directories += summary.unreadable_directories;
            walk_summary.depth_cap_hits += summary.depth_cap_hits;
        }
        if sink.is_cancel_requested()? {
            bail!("library scan cancelled");
        }
        let walk_summary = sink.completed_paths;
        sink.observer.on_reconciling(root.id, &walk_summary)?;
        let scan_complete = walk_summary.unreadable_directories == 0 && walk_summary.depth_cap_hits == 0;
        let report = self.repository.reconcile_root_scan(&root, &sink.scanned_files, scan_complete)?;
        Ok(LibraryScanExecutionReport {
            report,
            walk_summary,
        })
    }

    pub fn has_pending_probe_sources(&self) -> Result<bool> {
        Ok(!self.repository.list_pending_probe_sources(1)?.is_empty())
    }

    pub fn probe_pending_sources(&self, limit: u32) -> Result<MediaProbeReport> {
        let limit = limit.max(1);
        let pending_sources = self.repository.list_pending_probe_sources(limit)?;
        let mut report = MediaProbeReport::default();

        let results = map_concurrently(&pending_sources, PROBES_AT_ONCE, |source| {
            self.prober.probe(&source.path)
        });
        for (source, result) in pending_sources.into_iter().zip(results) {
            if matches!(&result, Err(error) if error.is::<MediaToolMissing>()) {
                // The file may be fine: it keeps waiting until the tool is installed.
                report.tool_missing = true;
                continue;
            }
            report.attempted_sources += 1;
            report.last_probed_source_id = Some(source.id);
            match result {
                Ok(details) => {
                    self.repository.apply_probe_success(source.id, &details)?;
                    report.succeeded_sources += 1;
                }
                Err(error) => {
                    self.repository
                        .apply_probe_failure(source.id, &error.to_string())?;
                    report.failed_sources += 1;
                }
            }
        }

        Ok(report)
    }

    pub fn root_ids(&self) -> Result<Vec<LibraryId>> {
        self.repository
            .list_roots()
            .map(|records| records.into_iter().map(|record| record.id).collect())
    }

    pub fn movies(
        &self,
        root_ids: &[LibraryId],
        page: LibraryBrowsePage,
    ) -> Result<MovieConnection> {
        if !self.content_filter.rule.unrestricted() {
            let rows=self.visible_movies(root_ids)?;
            let total_count=rows.len() as u64;
            let nodes=rows.into_iter().skip(page.offset as usize).take(page.limit as usize).map(movie_summary_from_record).collect();
            return Ok(MovieConnection{nodes,total_count});
        }
        let nodes = self
            .repository
            .list_movies_page(root_ids, page.limit, page.offset)?
            .into_iter()
            .map(movie_summary_from_record)
            .collect();
        let total_count = self.repository.count_movies(root_ids)?;
        Ok(MovieConnection { nodes, total_count })
    }

    pub fn movie(
        &self,
        movie_id: volt_model::identity::ids::MovieId,
    ) -> Result<Option<MovieDetail>> {
        let Some(movie) = self.repository.get_movie(movie_id)? else {
            return Ok(None);
        };
        if !movie.metadata_complete || !self.content_allowed(movie.poster_url.as_deref()) {
            return Ok(None);
        }
        let media_sources = self
            .repository
            .list_media_sources_for_movie(movie_id)?
            .into_iter()
            .map(media_source_summary_from_record)
            .collect();
        let movie_id_text = movie.id.to_string();
        let external_refs = self
            .repository
            .list_external_refs_for_owner(LibraryItemKind::Movie, &movie_id_text)?
            .into_iter()
            .map(external_ref_from_record)
            .collect();
        Ok(Some(MovieDetail {
            id: movie.id,
            library_root_id: movie.library_root_id,
            title: movie.title,
            sort_title: movie.sort_title,
            summary: movie.summary,
            release_year: movie.release_year,
            poster_url: movie.poster_url,
            runtime_ms: movie.runtime_ms,
            status: movie.status,
            studio: movie.studio,
            language: movie.language,
            external_refs,
            metadata_enrichment_state: movie.metadata_enrichment_state,
            metadata_provider: movie.metadata_provider,
            metadata_enriched_at_ms: movie.metadata_enriched_at_ms,
            metadata_complete: movie.metadata_complete,
            media_sources,
        }))
    }

    pub fn update_movie_metadata(
        &self,
        movie_id: MovieId,
        update: UpdateMovieMetadata,
    ) -> Result<Option<MovieDetail>> {
        if self
            .repository
            .update_movie_metadata(movie_id, &update)?
            .is_none()
        {
            return Ok(None);
        }
        self.movie(movie_id)
    }

    pub fn update_movie_metadata_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        update: UpdateMovieMetadata,
    ) -> Result<Option<ActionCommit<MovieDetail>>> {
        let Some(commit) = self.repository.update_movie_metadata_with_event(
            action_context,
            audit_actor,
            movie_id,
            &update,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .movie(value.id)?
            .ok_or_else(|| anyhow!("updated movie was not found after metadata update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn update_movie_poster_url_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        movie_id: MovieId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<MovieDetail>>> {
        let Some(commit) = self.repository.update_movie_poster_url_with_event(
            action_context,
            audit_actor,
            movie_id,
            poster_url,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .movie(value.id)?
            .ok_or_else(|| anyhow!("updated movie was not found after artwork update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn update_series_metadata(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
        update: UpdateSeriesMetadata,
    ) -> Result<Option<SeriesDetail>> {
        if self
            .repository
            .update_series_metadata(series_id, &update)?
            .is_none()
        {
            return Ok(None);
        }
        self.series_detail(series_id)
    }

    pub fn update_series_metadata_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: volt_model::identity::ids::SeriesId,
        update: UpdateSeriesMetadata,
    ) -> Result<Option<ActionCommit<SeriesDetail>>> {
        let Some(commit) = self.repository.update_series_metadata_with_event(
            action_context,
            audit_actor,
            series_id,
            &update,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .series_detail(value.id)?
            .ok_or_else(|| anyhow!("updated series was not found after metadata update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn update_series_poster_url_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        series_id: volt_model::identity::ids::SeriesId,
        poster_url: Option<&str>,
    ) -> Result<Option<ActionCommit<SeriesDetail>>> {
        let Some(commit) = self.repository.update_series_poster_url_with_event(
            action_context,
            audit_actor,
            series_id,
            poster_url,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .series_detail(value.id)?
            .ok_or_else(|| anyhow!("updated series was not found after artwork update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn update_season_metadata(
        &self,
        season_id: volt_model::identity::ids::SeasonId,
        update: UpdateSeasonMetadata,
    ) -> Result<Option<SeriesDetail>> {
        let Some(season) = self.repository.update_season_metadata(season_id, &update)? else {
            return Ok(None);
        };
        self.series_detail(season.series_id)
    }

    pub fn update_season_metadata_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        season_id: volt_model::identity::ids::SeasonId,
        update: UpdateSeasonMetadata,
    ) -> Result<Option<ActionCommit<SeasonDetail>>> {
        let Some(commit) = self.repository.update_season_metadata_with_event(
            action_context,
            audit_actor,
            season_id,
            &update,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .series_detail(value.series_id)?
            .and_then(|series| {
                series
                    .seasons
                    .into_iter()
                    .find(|season| season.id == value.id)
            })
            .ok_or_else(|| anyhow!("updated season was not found after metadata update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn update_episode_metadata(
        &self,
        episode_id: volt_model::identity::ids::EpisodeId,
        update: UpdateEpisodeMetadata,
    ) -> Result<Option<EpisodeDetail>> {
        let Some(episode) = self
            .repository
            .update_episode_metadata(episode_id, &update)?
        else {
            return Ok(None);
        };
        self.series_detail(episode.series_id).map(|series| {
            series.and_then(|series| {
                series
                    .seasons
                    .into_iter()
                    .flat_map(|season| season.episodes)
                    .find(|episode| episode.id == episode_id)
            })
        })
    }

    pub fn update_episode_metadata_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        episode_id: volt_model::identity::ids::EpisodeId,
        update: UpdateEpisodeMetadata,
    ) -> Result<Option<ActionCommit<EpisodeDetail>>> {
        let Some(commit) = self.repository.update_episode_metadata_with_event(
            action_context,
            audit_actor,
            episode_id,
            &update,
        )?
        else {
            return Ok(None);
        };
        let ActionCommit {
            value,
            primary_event,
            secondary_events,
        } = commit;
        let detail = self
            .series_detail(value.series_id)?
            .and_then(|series| {
                series
                    .seasons
                    .into_iter()
                    .flat_map(|season| season.episodes)
                    .find(|episode| episode.id == value.id)
            })
            .ok_or_else(|| anyhow!("updated episode was not found after metadata update"))?;
        Ok(Some(
            ActionCommit::new(detail, primary_event).with_secondary_events(secondary_events),
        ))
    }

    pub fn media_source(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Option<MediaSourceSummary>> {
        self.repository
            .get_media_source(media_source_id)
            .map(|source| source.map(media_source_summary_from_record))
    }

    pub fn media_sources_for_item_id(&self, item_id: &str) -> Result<Vec<MediaSourceSummary>> {
        let trimmed = item_id.trim();
        let movie_id = trimmed.parse::<MovieId>()?;
        if let Some(movie) = self.repository.get_movie(movie_id)?
            && movie.metadata_complete
        {
            return self
                .repository
                .list_media_sources_for_movie(movie_id)
                .map(|sources| {
                    sources
                        .into_iter()
                        .map(media_source_summary_from_record)
                        .collect()
                });
        }

        let episode_id = trimmed.parse::<EpisodeId>()?;
        let Some(episode) = self.repository.get_episode(episode_id)? else {
            return Ok(Vec::new());
        };
        if !episode.metadata_complete {
            return Ok(Vec::new());
        }
        self.repository
            .list_media_sources_for_episode(episode_id)
            .map(|sources| {
                sources
                    .into_iter()
                    .map(media_source_summary_from_record)
                    .collect()
            })
    }

    pub fn root_ids_for_external_ref(
        &self,
        owner_kind: LibraryItemKind,
        namespace: &str,
        value: &str,
    ) -> Result<Vec<LibraryId>> {
        let namespace = namespace.trim();
        let value = value.trim();
        if namespace.is_empty() {
            bail!("metadata external ref namespace cannot be empty");
        }
        if value.is_empty() {
            bail!("metadata external ref value cannot be empty");
        }

        self.repository
            .list_root_ids_for_external_ref(owner_kind, namespace, value)
    }

    pub fn series(
        &self,
        root_ids: &[LibraryId],
        page: LibraryBrowsePage,
    ) -> Result<SeriesConnection> {
        if !self.content_filter.rule.unrestricted() {
            let rows=self.visible_series(root_ids)?;
            let total_count=rows.len() as u64;
            let nodes=rows.into_iter().skip(page.offset as usize).take(page.limit as usize).map(series_summary_from_record).collect();
            return Ok(SeriesConnection{nodes,total_count});
        }
        let nodes = self
            .repository
            .list_series_page(root_ids, page.limit, page.offset)?
            .into_iter()
            .map(series_summary_from_record)
            .collect();
        let total_count = self.repository.count_series(root_ids)?;
        Ok(SeriesConnection { nodes, total_count })
    }

    pub fn series_detail(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
    ) -> Result<Option<SeriesDetail>> {
        self.series_projection(series_id, true)
    }

    /// Cards, queues and episode lists need episode metadata, not every source's
    /// probe output and provider references. Playback and full title details keep
    /// using `series_detail`; this projection is never used to choose a stream.
    pub(crate) fn series_browse_detail(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
    ) -> Result<Option<SeriesDetail>> {
        self.series_projection(series_id, false)
    }

    fn series_projection(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
        include_sources: bool,
    ) -> Result<Option<SeriesDetail>> {
        let Some(series) = self.repository.get_series(series_id)? else {
            return Ok(None);
        };
        if !series.metadata_complete || !self.content_allowed(series.poster_url.as_deref()) {
            return Ok(None);
        }
        let seasons = self.repository.list_seasons_for_series(series_id)?;
        let episodes = self.repository.list_episodes_for_series(series_id)?;
        let series_id_text = series.id.to_string();
        let series_external_refs = if include_sources {
            self.repository.list_external_refs_for_owner(LibraryItemKind::Series, &series_id_text)?
                .into_iter().map(external_ref_from_record).collect()
        } else { Vec::new() };

        let mut sources_by_episode: std::collections::HashMap<String, Vec<_>> = std::collections::HashMap::new();
        let mut refs_by_episode: std::collections::HashMap<String, Vec<_>> = std::collections::HashMap::new();
        if include_sources {
            for source in self.repository.list_media_sources_for_series(series_id)? {
                if let Some(owner) = source.owner_id.clone() {
                    sources_by_episode.entry(owner).or_default().push(media_source_summary_from_record(source));
                }
            }
            for reference in self.repository.list_episode_external_refs_for_series(series_id)? {
                refs_by_episode.entry(reference.owner_id.clone()).or_default().push(external_ref_from_record(reference));
            }
        }

        let seasons = seasons
            .into_iter()
            .map(|season| volt_model::library::SeasonDetail {
                id: season.id,
                series_id: season.series_id,
                season_number: season.season_number,
                title: season.title,
                episodes: episodes
                    .iter()
                    .filter(|episode| episode.season_id == season.id)
                    .map(|episode| volt_model::library::EpisodeDetail {
                        id: episode.id,
                        series_id: episode.series_id,
                        season_id: episode.season_id,
                        title: episode.title.clone(),
                        episode_number: episode.episode_number,
                        summary: episode.summary.clone(),
                        runtime_ms: episode.runtime_ms,
                        aired_on: episode.aired_on.clone(),
                        absolute_number: episode.absolute_number,
                        is_filler: episode.is_filler,
                        is_recap: episode.is_recap,
                        external_refs: refs_by_episode
                            .get(&episode.id.to_string())
                            .cloned()
                            .unwrap_or_default(),
                        metadata_enrichment_state: episode.metadata_enrichment_state,
                        metadata_provider: episode.metadata_provider.clone(),
                        metadata_enriched_at_ms: episode.metadata_enriched_at_ms,
                        metadata_complete: episode.metadata_complete,
                        media_sources: sources_by_episode
                            .get(&episode.id.to_string())
                            .cloned()
                            .unwrap_or_default(),
                    })
                    .collect(),
            })
            .collect();

        Ok(Some(SeriesDetail {
            id: series.id,
            library_root_id: series.library_root_id,
            title: series.title,
            sort_title: series.sort_title,
            summary: series.summary,
            year: series.year,
            first_aired_on: series.first_aired_on,
            poster_url: series.poster_url,
            runtime_ms: series.runtime_ms,
            status: series.status,
            network: series.network,
            country: series.country,
            language: series.language,
            external_refs: series_external_refs,
            metadata_enrichment_state: series.metadata_enrichment_state,
            metadata_provider: series.metadata_provider,
            metadata_enriched_at_ms: series.metadata_enriched_at_ms,
            metadata_complete: series.metadata_complete,
            seasons,
        }))
    }

    pub fn repository(&self) -> &R {
        &self.repository
    }

    pub fn now_ms(&self) -> u64 {
        TimestampMs::now().0
    }
}

#[derive(Debug)]
struct NoopLibraryScanObserver;

impl LibraryScanObserver for NoopLibraryScanObserver {
    fn on_progress(&mut self, _progress: &LibraryWalkProgress) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
struct CollectingLibraryScanSink<'a, O> {
    observer: &'a mut O,
    completed_paths: LibraryWalkSummary,
    scanned_files: Vec<ScannedMediaFile>,
}

impl<'a, O> CollectingLibraryScanSink<'a, O> {
    fn new(observer: &'a mut O) -> Self {
        Self {
            observer,
            completed_paths: LibraryWalkSummary::default(),
            scanned_files: Vec::new(),
        }
    }
}

impl<O> LibraryScanSink for CollectingLibraryScanSink<'_, O>
where
    O: LibraryScanObserver,
{
    fn push_batch(&mut self, batch: Vec<ScannedMediaFile>) -> Result<()> {
        self.scanned_files.extend(batch);
        Ok(())
    }

    fn report_progress(&mut self, progress: &LibraryWalkProgress) -> Result<()> {
        let previous = &self.completed_paths;
        self.observer.on_progress(&LibraryWalkProgress {
            directories_visited: previous.directories_visited + progress.directories_visited,
            files_examined: previous.files_examined + progress.files_examined,
            candidates_accepted: previous.candidates_accepted + progress.candidates_accepted,
            items_ignored: previous.items_ignored + progress.items_ignored,
            unreadable_directories: previous.unreadable_directories + progress.unreadable_directories,
            depth_cap_hits: previous.depth_cap_hits + progress.depth_cap_hits,
        })
    }

    fn is_cancel_requested(&mut self) -> Result<bool> {
        self.observer.is_cancel_requested()
    }
}

fn candidate_summary_from_record(
    record: IngestCandidateWithSourceRecord,
) -> IngestCandidateSummary {
    IngestCandidateSummary {
        id: record.candidate.id,
        library_root_id: record.candidate.library_root_id,
        media_source: media_source_summary_from_record(record.source),
        ingest_status: record.candidate.ingest_status,
        metadata_status: record.candidate.metadata_status,
        discovered_at_ms: record.candidate.discovered_at_ms,
        updated_at_ms: record.candidate.updated_at_ms,
        unavailable_at_ms: record.candidate.unavailable_at_ms,
    }
}

fn movie_summary_from_record(
    record: crate::library::record::MovieRecord,
) -> volt_model::library::MovieSummary {
    volt_model::library::MovieSummary {
        id: record.id,
        library_root_id: record.library_root_id,
        title: record.title,
        sort_title: record.sort_title,
        release_year: record.release_year,
        poster_url: record.poster_url,
        runtime_ms: record.runtime_ms,
        metadata_complete: record.metadata_complete,
    }
}

fn series_summary_from_record(
    record: crate::library::record::SeriesRecord,
) -> volt_model::library::SeriesSummary {
    volt_model::library::SeriesSummary {
        id: record.id,
        library_root_id: record.library_root_id,
        title: record.title,
        sort_title: record.sort_title,
        year: record.year,
        poster_url: record.poster_url,
        metadata_complete: record.metadata_complete,
    }
}

/// What a title lists under "Media information" for one file.
pub(crate) fn media_info(path: &str, details: &MediaSourceTechnicalDetails) -> PlayerMediaInfo {
    PlayerMediaInfo {
        width: details.width,
        height: details.height,
        video_codec: details.video_codec.clone(),
        video_bit_depth: details.video_bit_depth,
        frame_rate: details.frame_rate,
        bitrate_bps: details.bitrate_bps,
        audio: details
            .audio_tracks
            .iter()
            .map(|track| PlayerMediaAudio {
                language: track.language.clone(),
                codec: track.codec.clone(),
                profile: track.profile.clone(),
                channels: track.channels,
                title: track.title.clone(),
            })
            .collect(),
        subtitles: details
            .subtitle_tracks
            .iter()
            .map(|track| PlayerMediaSubtitle {
                language: track.language.clone(),
                title: track.title.clone(),
                is_forced: track.is_forced,
                is_sdh: track.is_sdh,
            })
            .chain(crate::artifacts::service::subtitle_files_beside(path))
            .collect(),
    }
}

/// The badges for a file: its resolution, HDR, Dolby Vision and Dolby Atmos.
pub(crate) fn media_features(details: &MediaSourceTechnicalDetails) -> Vec<String> {
    let mut features = Vec::new();
    if let Some(width) = details.width {
        features.push(resolution_label(width).into());
    }
    if details
        .video_dovi_profile
        .is_some_and(|profile| profile > 0)
    {
        features.push("Dolby Vision".into());
    }
    if details
        .video_color_transfer
        .as_deref()
        .is_some_and(|transfer| matches!(transfer, "smpte2084" | "arib-std-b67"))
        || details
            .video_dovi_profile
            .is_some_and(|profile| profile > 0)
    {
        features.push("HDR".into());
    }
    if details.audio_tracks.iter().any(|track| {
        track.profile.as_deref().is_some_and(|profile| {
            let profile = profile.to_ascii_lowercase();
            profile.contains("atmos") || profile.contains("joc")
        })
    }) {
        features.push("Dolby Atmos".into());
    }
    features
}

pub(crate) fn media_source_summary_from_record(
    record: crate::library::record::MediaSourceRecord,
) -> MediaSourceSummary {
    MediaSourceSummary {
        id: record.id,
        library_root_id: record.library_root_id,
        owner_kind: record.owner_kind,
        owner_id: record.owner_id,
        path: record.path,
        relative_path: record.relative_path,
        display_name: record.display_name,
        file_size_bytes: record.file_size_bytes,
        modified_at_ms: record.modified_at_ms,
        source_signature_scheme: record.source_signature_scheme,
        source_signature_value: record.source_signature_value,
        availability: record.availability,
        probe_status: record.probe_status,
        probe_error: record.probe_error,
        technical_details: record
            .technical_details_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
    }
}

fn external_ref_from_record(
    record: crate::library::record::MetadataExternalRefRecord,
) -> MetadataExternalRef {
    MetadataExternalRef {
        namespace: record.namespace,
        value: record.value,
    }
}
