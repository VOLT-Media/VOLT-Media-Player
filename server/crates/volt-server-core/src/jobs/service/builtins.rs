use std::sync::Arc;

use anyhow::Result;
use serde_json::json;
use volt_model::common::time::TimestampMs;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};
use volt_model::operations::EVENT_LOG_PRUNED_TOPIC;

use crate::audit::model::{ActionContext, AuditActorRef};
use crate::audit::service::AuditService;
use crate::event_bus::EventBus;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::JobRunContext;
use crate::retention::events::publish_event_log_pruned;
use crate::retention::service::EventRetentionService;

pub(super) const EVENT_LOG_PRUNE_JOB_ID: &str = "operations.event_log_prune";

pub(super) fn event_log_prune_registered_job(
    retention: EventRetentionService,
    audit: AuditService,
    event_bus: Arc<EventBus>,
) -> (RegisteredJob, &'static str) {
    let mut registration = JobRegistration::new(
        EVENT_LOG_PRUNE_JOB_ID,
        "Event Log Prune",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: EVENT_LOG_PRUNE_JOB_ID.to_string(),
        },
        JobSchedule::Interval {
            anchor_at_ms: TimestampMs::now().0.saturating_add(24 * 60 * 60 * 1000),
            interval_secs: 24 * 60 * 60,
        },
    );
    registration.description =
        Some("Prunes old durable events from the event log on a 24-hour interval.".to_string());
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;

    (
        RegisteredJob {
            registration,
            executor: Arc::new(EventLogPruneExecutor {
                retention,
                audit,
                event_bus,
            }),
        },
        EVENT_LOG_PRUNED_TOPIC,
    )
}

#[derive(Debug)]
struct EventLogPruneExecutor {
    retention: EventRetentionService,
    audit: AuditService,
    event_bus: Arc<EventBus>,
}

impl JobExecutor for EventLogPruneExecutor {
    fn execute(&self, context: &JobRunContext) -> Result<JobExecutionOutcome> {
        if context.deadline_exceeded() {
            return Ok(JobExecutionOutcome::failed(
                "timeout",
                "job exceeded its configured timeout",
                Some(json!({ "message": "job exceeded its configured timeout" })),
            ));
        }

        let report = self.retention.prune_default()?;
        publish_event_log_pruned(
            &self.audit,
            &self.event_bus,
            &ActionContext::system(),
            AuditActorRef::system(false),
            &report,
            true,
        )?;

        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "event log prune completed",
            "itemsProcessed": report.deleted_event_count,
            "itemsSkipped": 0_u64,
        })))
    }
}
