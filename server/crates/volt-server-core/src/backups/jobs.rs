use std::sync::Arc;

use anyhow::Result;
use serde_json::json;
use volt_model::jobs::{
    JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule, JobTriggerKind,
};

use super::BackupService;
use super::model::BackupTrigger;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::JobRunContext;

pub const SERVER_BACKUP_JOB_ID: &str = "backups.create";

pub fn register_backup_job(backups: BackupService, schedule: JobSchedule) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        SERVER_BACKUP_JOB_ID,
        "Back Up Server",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: SERVER_BACKUP_JOB_ID.to_string(),
        },
        schedule,
    );
    registration.description = Some(
        "Saves accounts, settings, libraries, watch history and artwork to a backup file."
            .to_string(),
    );
    registration.timeout_secs = Some(4 * 3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(BackupExecutor { backups }),
    }
}

#[derive(Debug)]
struct BackupExecutor {
    backups: BackupService,
}

impl JobExecutor for BackupExecutor {
    fn execute(&self, context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let trigger = match context.trigger_kind() {
            JobTriggerKind::Schedule => BackupTrigger::Scheduled,
            _ => BackupTrigger::Manual,
        };
        let backup = self.backups.create(trigger, None)?;
        let removed = if trigger == BackupTrigger::Scheduled {
            self.backups.prune()?
        } else {
            0
        };
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "server backup completed",
            "fileName": backup.file_name,
            "sizeBytes": backup.size_bytes,
            "removedBackups": removed,
        })))
    }
}
