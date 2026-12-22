use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};

use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::JobRunContext;
use crate::library::repository::LibraryRepository;
use crate::metadata::model::MetadataResolutionReport;
use crate::metadata::service::{MetadataResolver, MetadataService};

pub const RESOLVE_PENDING_METADATA_JOB_ID: &str = "library.resolve_pending_metadata";

/// Titles saved together. Pages that show the library refresh after each batch.
const FILES_PER_BATCH: u32 = 64;
/// A run starts no new batch after this long, so other work and a server restart never
/// wait for a whole library. A follow-up run continues where it stopped.
const RUN_FOR: Duration = Duration::from_secs(15);

pub fn register_resolve_pending_metadata_job<R, Resolver>(
    metadata: MetadataService<R, Resolver>,
    event_bus: Arc<crate::event_bus::EventBus>,
    jobs: crate::jobs::service::JobsService,
) -> RegisteredJob
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    Resolver: MetadataResolver + Clone + std::fmt::Debug + 'static,
{
    let mut registration = JobRegistration::new(
        RESOLVE_PENDING_METADATA_JOB_ID,
        "Resolve Pending Library Metadata",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "library.resolve_pending_metadata".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description = Some(
        "Promotes probed ingest candidates into movies and episodes using the configured metadata sources, with local details as the fallback."
            .to_string(),
    );
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;

    RegisteredJob {
        registration,
        executor: Arc::new(ResolvePendingMetadataExecutor {
            metadata,
            event_bus,
            jobs,
        }),
    }
}

#[derive(Debug)]
struct ResolvePendingMetadataExecutor<R, Resolver> {
    metadata: MetadataService<R, Resolver>,
    event_bus: Arc<crate::event_bus::EventBus>,
    jobs: crate::jobs::service::JobsService,
}

impl<R, Resolver> JobExecutor for ResolvePendingMetadataExecutor<R, Resolver>
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    Resolver: MetadataResolver + Clone + std::fmt::Debug + 'static,
{
    fn execute(&self, context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let started = Instant::now();
        let mut report = MetadataResolutionReport::default();
        let more = loop {
            let batch = self.metadata.resolve_pending_metadata(FILES_PER_BATCH)?;
            report.add(&batch);
            if batch.attempted_candidates > 0 {
                self.event_bus.publish(
                    volt_model::events::topic::EventTopic::new(
                        crate::metadata::events::LIBRARY_METADATA_RESOLVED_TOPIC,
                    ),
                    serde_json::to_value(&batch)?,
                )?;
                context.set_progress(
                    None,
                    Some(format!("{} files matched", report.attempted_candidates)),
                    None,
                )?;
            }
            if batch.attempted_candidates < FILES_PER_BATCH {
                break false;
            }
            if started.elapsed() >= RUN_FOR {
                break true;
            }
        };
        if more {
            self.jobs.run_job_now(
                &crate::audit::model::ActionContext::system(),
                &crate::authz::model::ActorContext::system(),
                RESOLVE_PENDING_METADATA_JOB_ID,
            )?;
        }
        if report.attempted_candidates > 0 {
            // New matches have a cast to fetch. That job also runs daily, so missing it
            // here only delays the cast.
            if let Err(error) = self.jobs.run_job_now(
                &crate::audit::model::ActionContext::system(),
                &crate::authz::model::ActorContext::system(),
                crate::metadata::people::REFRESH_CREDITS_JOB_ID,
            ) {
                tracing::debug!(%error, "cast refresh was not started");
            }
        }
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "metadata enrichment pass completed",
            "attemptedCandidates": report.attempted_candidates,
            "resolvedMovies": report.resolved_movies,
            "resolvedEpisodes": report.resolved_episodes,
            "failedCandidates": report.failed_candidates,
            "smgEnrichedMovies": report.smg_enriched_movies,
            "smgEnrichedEpisodes": report.smg_enriched_episodes,
            "localFallbackMovies": report.local_fallback_movies,
            "localFallbackEpisodes": report.local_fallback_episodes,
            "providerMisses": report.provider_misses,
            "providerAmbiguities": report.provider_ambiguities,
            "providerErrors": report.provider_errors,
            "batchSearchRequestsSent": report.batch_search_requests_sent,
            "detailHydrationsSent": report.detail_hydrations_sent,
            "lastCandidateId": report.last_candidate_id.map(|id| id.to_string()),
        })))
    }
}

pub fn register_metadata_hydration_job<R, Resolver>(
    metadata: MetadataService<R, Resolver>,
    jobs: crate::jobs::service::JobsService,
) -> RegisteredJob
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    Resolver: MetadataResolver + Clone + std::fmt::Debug + 'static,
{
    let mut registration = JobRegistration::new(
        "library.hydrate_metadata",
        "Refresh cached metadata",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".into(),
            family_key: "library.hydrate_metadata".into(),
        },
        JobSchedule::Interval {
            anchor_at_ms: volt_model::common::time::TimestampMs::now().0 + 5_000,
            interval_secs: 6 * 60 * 60,
        },
    );
    registration.description = Some("Refreshes SMG metadata and encoded local artwork every six hours. Browsing always uses VOLT's persisted data.".into());
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(HydrateMetadataExecutor { metadata, jobs }),
    }
}

#[derive(Debug)]
struct HydrateMetadataExecutor<R, Resolver> {
    metadata: MetadataService<R, Resolver>,
    jobs: crate::jobs::service::JobsService,
}
impl<R, Resolver> JobExecutor for HydrateMetadataExecutor<R, Resolver>
where
    R: LibraryRepository + Clone + std::fmt::Debug + 'static,
    Resolver: MetadataResolver + Clone + std::fmt::Debug + 'static,
{
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let queued = self.metadata.queue_periodic_hydration()?;
        if queued > 0 {
            self.jobs.run_job_now(
                &crate::audit::model::ActionContext::system(),
                &crate::authz::model::ActorContext::system(),
                RESOLVE_PENDING_METADATA_JOB_ID,
            )?;
        }
        Ok(JobExecutionOutcome::succeeded(
            json!({ "queuedCandidates": queued }),
        ))
    }
}
