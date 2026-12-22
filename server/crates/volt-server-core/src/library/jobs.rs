use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;
use volt_model::identity::ids::LibraryId;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};

use crate::artifacts::jobs::DERIVE_PENDING_SEEK_ARTIFACTS_JOB_ID;
use crate::artifacts::jobs::DERIVE_PENDING_SUBTITLES_JOB_ID;
use crate::audit::model::ActionContext;
use crate::authz::model::ActorContext;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::{JobRunContext, JobsService};
use crate::library::model::MediaProbeReport;
use crate::library::probe::port::MediaSourceProber;
use crate::library::repository::LibraryRepository;
use crate::library::scanner::filesystem::LocalFilesystemScanner;
use crate::library::scanner::port::LibraryScanner;
use crate::library::service::{LibraryScanExecutionReport, LibraryScanObserver, LibraryService};
use crate::metadata::jobs::RESOLVE_PENDING_METADATA_JOB_ID;

const PROBE_BATCH_SIZE: u32 = 32;
/// A run starts no new batch after this long; a follow-up run continues.
const PROBE_RUN_FOR: Duration = Duration::from_secs(15);

pub const PROBE_PENDING_SOURCES_JOB_ID: &str = "library.probe_pending_sources";

pub fn scan_root_job_id(root_id: LibraryId) -> String {
    format!("library.scan_root.{root_id}")
}

pub fn register_probe_pending_job<R, S, P>(
    library: LibraryService<R, S, P>,
    jobs: JobsService,
) -> RegisteredJob
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    S: LibraryScanner + 'static,
    P: MediaSourceProber + 'static,
{
    let mut registration = JobRegistration::new(
        PROBE_PENDING_SOURCES_JOB_ID,
        "Probe Pending Media Sources",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "library.probe_pending_sources".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description = Some(
        "Runs ffprobe across pending media sources discovered during library scans.".to_string(),
    );
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;

    RegisteredJob {
        registration,
        executor: Arc::new(ProbePendingSourcesExecutor { library, jobs }),
    }
}

pub fn register_scan_root_job<R, P>(
    library: LibraryService<R, LocalFilesystemScanner, P>,
    jobs: JobsService,
    root_id: LibraryId,
    root_name: &str,
) -> RegisteredJob
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    P: MediaSourceProber + 'static,
{
    let mut registration = JobRegistration::new(
        scan_root_job_id(root_id),
        format!("Scan Library Root: {root_name}"),
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "library.scan_root".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description = Some(
        "Walks one library root, reconciles discovered media files, and flags changed files for probe."
            .to_string(),
    );
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = true;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;

    RegisteredJob {
        registration,
        executor: Arc::new(ScanRootExecutor {
            library,
            jobs,
            root_id,
        }),
    }
}

#[derive(Debug)]
struct ProbePendingSourcesExecutor<R, S, P> {
    library: LibraryService<R, S, P>,
    jobs: JobsService,
}

impl<R, S, P> ProbePendingSourcesExecutor<R, S, P> {
    fn start_matching(&self) -> Result<()> {
        self.jobs.run_job_now(
            &ActionContext::system(),
            &ActorContext::system(),
            RESOLVE_PENDING_METADATA_JOB_ID,
        )?;
        Ok(())
    }
}

impl<R, S, P> JobExecutor for ProbePendingSourcesExecutor<R, S, P>
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    S: LibraryScanner + 'static,
    P: MediaSourceProber + 'static,
{
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let started = Instant::now();
        let mut report = MediaProbeReport::default();
        let more = loop {
            let batch = self.library.probe_pending_sources(PROBE_BATCH_SIZE)?;
            let first = report.succeeded_sources == 0;
            report.attempted_sources += batch.attempted_sources;
            report.succeeded_sources += batch.succeeded_sources;
            report.failed_sources += batch.failed_sources;
            report.last_probed_source_id =
                batch.last_probed_source_id.or(report.last_probed_source_id);
            report.tool_missing = batch.tool_missing;
            if first && batch.succeeded_sources > 0 {
                // Matching runs alongside, so the first titles show up at once.
                self.start_matching()?;
            }
            if batch.attempted_sources < PROBE_BATCH_SIZE {
                break false;
            }
            if started.elapsed() >= PROBE_RUN_FOR {
                break true;
            }
        };
        if report.succeeded_sources > 0 {
            self.start_matching()?;
            let _ = self.jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                DERIVE_PENDING_SUBTITLES_JOB_ID,
            )?;
            let _ = self.jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                DERIVE_PENDING_SEEK_ARTIFACTS_JOB_ID,
            )?;
        }
        if more {
            self.jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                PROBE_PENDING_SOURCES_JOB_ID,
            )?;
        }
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": if report.tool_missing {
                "FFmpeg is not installed, so new files are waiting to be read"
            } else {
                "probe pass completed"
            },
            "attemptedSources": report.attempted_sources,
            "succeededSources": report.succeeded_sources,
            "failedSources": report.failed_sources,
            "lastProbedSourceId": report.last_probed_source_id.map(|id| id.to_string()),
        })))
    }
}

#[derive(Debug)]
struct ScanRootExecutor<R, P> {
    library: LibraryService<R, LocalFilesystemScanner, P>,
    jobs: JobsService,
    root_id: LibraryId,
}

impl<R, P> JobExecutor for ScanRootExecutor<R, P>
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    P: MediaSourceProber + 'static,
{
    fn execute(&self, context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let roots = self.library.roots()?;
        let Some(root) = roots
            .iter()
            .find(|root| root.id == self.root_id && root.enabled)
        else {
            return Ok(JobExecutionOutcome::succeeded(
                json!({"message": "library disabled"}),
            ));
        };
        context.set_progress(
            Some(0.0),
            Some("Preparing library walk".to_string()),
            Some(json!({
                "phase": "walking",
                "rootId": self.root_id.to_string(),
            })),
        )?;
        let mut observer = JobBackedScanObserver::new(context);
        let execution = match self
            .library
            .scan_root_with_observer(self.root_id, &mut observer)
        {
            Ok(execution) => execution,
            Err(_error) if context.is_cancel_requested()? => {
                return Ok(JobExecutionOutcome::cancelled(Some(json!({
                    "message": "library root scan cancelled",
                    "rootId": self.root_id.to_string(),
                }))));
            }
            Err(error) => return Err(error),
        };
        let summary_json = scan_summary_json(self.root_id, &execution);
        let walk_summary = execution.walk_summary.clone();
        let report = execution.report;
        if context.is_cancel_requested()? {
            return Ok(JobExecutionOutcome::cancelled(Some(json!({
                "message": "library root scan cancelled",
                "rootId": self.root_id.to_string(),
                "walk": walk_summary,
            }))));
        }
        if report.pending_probe_sources > 0 {
            let _ = self.jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                PROBE_PENDING_SOURCES_JOB_ID,
            )?;
        }
        if !matches!(root.collection_type.as_deref(), Some("music" | crate::books::COLLECTION_TYPE | super::service::RETIRED_GAMES_COLLECTION_TYPE)) {
            self.jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                RESOLVE_PENDING_METADATA_JOB_ID,
            )?;
        }
        context.set_progress(
            Some(100.0),
            Some("Library walk finalized".to_string()),
            Some(summary_json.clone()),
        )?;

        Ok(JobExecutionOutcome::succeeded(summary_json))
    }
}

#[derive(Debug)]
struct JobBackedScanObserver<'a> {
    context: &'a JobRunContext,
    last_report: Option<Instant>,
}

impl<'a> JobBackedScanObserver<'a> {
    fn new(context: &'a JobRunContext) -> Self {
        Self {
            context,
            last_report: None,
        }
    }
}

impl LibraryScanObserver for JobBackedScanObserver<'_> {
    fn on_progress(&mut self, progress: &crate::library::model::LibraryWalkProgress) -> Result<()> {
        if self
            .last_report
            .is_some_and(|last| last.elapsed() < Duration::from_secs(1))
        {
            return Ok(());
        }
        self.last_report = Some(Instant::now());
        self.context.set_progress(
            None,
            Some(format!(
                "Checking folders · {} files examined · {} media files found",
                progress.files_examined, progress.candidates_accepted
            )),
            Some(json!({
                "phase": "walking",
                "directoriesVisited": progress.directories_visited,
                "filesExamined": progress.files_examined,
                "candidatesAccepted": progress.candidates_accepted,
                "itemsIgnored": progress.items_ignored,
                "unreadableDirectories": progress.unreadable_directories,
                "depthCapHits": progress.depth_cap_hits,
            })),
        )
    }

    fn on_reconciling(
        &mut self,
        root: LibraryId,
        summary: &crate::library::model::LibraryWalkSummary,
    ) -> Result<()> {
        self.context.set_progress(
            None,
            Some(format!(
                "Updating library · {} media files found",
                summary.candidates_accepted
            )),
            Some(json!({ "phase": "reconciling", "rootId": root.to_string(), "walk": summary })),
        )
    }

    fn is_cancel_requested(&mut self) -> Result<bool> {
        self.context.is_cancel_requested()
    }
}

fn scan_summary_json(
    root_id: LibraryId,
    execution: &LibraryScanExecutionReport,
) -> serde_json::Value {
    json!({
        "message": "library root scan completed",
        "phase": "finalizing",
        "rootId": root_id.to_string(),
        "walk": execution.walk_summary,
        "discoveredSources": execution.report.discovered_sources,
        "movedSources": execution.report.moved_sources,
        "changedSources": execution.report.changed_sources,
        "unavailableSources": execution.report.unavailable_sources,
        "unchangedSources": execution.report.unchanged_sources,
        "pendingProbeSources": execution.report.pending_probe_sources,
        "ambiguousMoveFallbacksAttempted": execution.report.ambiguous_move_fallbacks_attempted,
        "ambiguousMoveFallbacksResolved": execution.report.ambiguous_move_fallbacks_resolved,
    })
}
