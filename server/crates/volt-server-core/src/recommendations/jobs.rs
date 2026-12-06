use super::service::RecommendationService;
use crate::jobs::{
    model::{JobExecutionOutcome, JobRegistration},
    registry::{JobExecutor, RegisteredJob},
    service::JobRunContext,
};
use anyhow::Result;
use std::sync::Arc;
use volt_model::{
    common::time::TimestampMs,
    jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule},
};

pub fn register(service: RecommendationService) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        "recommendations.learn",
        "Update personalised recommendations",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".into(),
            family_key: "recommendations.learn".into(),
        },
        JobSchedule::Interval {
            anchor_at_ms: TimestampMs::now().0 + 1000,
            interval_secs: 15,
        },
    );
    registration.description=Some("Locally indexes changed metadata, learns from durable playback and interaction events, attributes outcomes and rotates recommendation history.".into());
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    registration.timeout_secs = Some(120);
    RegisteredJob {
        registration,
        executor: Arc::new(Executor(service)),
    }
}
#[derive(Debug)]
struct Executor(RecommendationService);
impl JobExecutor for Executor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        Ok(JobExecutionOutcome::succeeded(self.0.maintain()?))
    }
}
