use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;

use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::service::JobRunContext;

pub trait JobExecutor: Send + Sync + std::fmt::Debug {
    fn execute(&self, context: &JobRunContext) -> Result<JobExecutionOutcome>;
}

#[derive(Debug)]
pub struct RegisteredJob {
    pub registration: JobRegistration,
    pub executor: Arc<dyn JobExecutor>,
}

#[derive(Debug, Default)]
pub struct JobRegistry {
    jobs: HashMap<String, RegisteredJob>,
}

impl JobRegistry {
    pub fn insert(&mut self, registered: RegisteredJob) {
        self.jobs
            .insert(registered.registration.id.clone(), registered);
    }

    pub fn get(&self, id: &str) -> Option<&RegisteredJob> {
        self.jobs.get(id)
    }

    pub fn registrations(&self) -> impl Iterator<Item = &RegisteredJob> {
        self.jobs.values()
    }
}
