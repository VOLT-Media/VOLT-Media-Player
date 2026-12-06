use serde::{Deserialize, Serialize};
use volt_model::jobs::{JobDefinition, JobRun};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DescribeJobsResponse {
    pub jobs: Vec<JobDefinition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunJobRequest {
    pub job_id: String,
    pub job_run_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunJobResponse {
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CancelJobRequest {
    pub job_run_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CancelJobResponse {
    pub accepted: bool,
}
