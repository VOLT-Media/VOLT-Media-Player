use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobRegistrationStateSnapshot {
    Registered,
    Unregistered,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobOwnerKindSnapshot {
    FirstParty,
    Plugin,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobWeekdaySnapshot {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobScheduleKindSnapshot {
    Manual,
    OnceAt,
    Interval,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobConcurrencyPolicySnapshot {
    Singleton,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobTriggerKindSnapshot {
    Manual,
    Schedule,
    DomainMutation,
    StartupRecovery,
    Plugin,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobRunStateSnapshot {
    Queued,
    Running,
    Succeeded,
    Failed,
    CancelRequested,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobEventKindSnapshot {
    JobRegistered,
    JobUpdated,
    JobRunQueued,
    JobRunStarted,
    JobRunProgressed,
    JobRunCompleted,
    JobRunFailed,
    JobRunCancelled,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobRequesterRoleSnapshot {
    Anonymous,
    User,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobRunDispositionSnapshot {
    StartedNew,
    ReturnedActive,
    QueuedAfterCurrent,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobSummarySnapshot {
    pub id: String,
    pub display_name: String,
    pub registration_state: JobRegistrationStateSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobOwnerSnapshot {
    pub kind: JobOwnerKindSnapshot,
    pub owner_id: String,
    pub family_key: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobScheduleSnapshot {
    pub kind: JobScheduleKindSnapshot,
    pub once_at_ms: Option<u64>,
    pub anchor_at_ms: Option<u64>,
    pub interval_secs: Option<u64>,
    pub weekday: Option<JobWeekdaySnapshot>,
    pub hour: Option<i32>,
    pub minute: Option<i32>,
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobDefinitionSnapshot {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub owner: JobOwnerSnapshot,
    pub schedule: JobScheduleSnapshot,
    pub enabled: bool,
    pub deferred_until_ms: Option<u64>,
    pub next_run_at_ms: Option<u64>,
    pub last_run_id: Option<String>,
    pub last_run_state: Option<JobRunStateSnapshot>,
    pub last_run_started_at_ms: Option<u64>,
    pub last_run_finished_at_ms: Option<u64>,
    pub last_run_error_code: Option<String>,
    pub timeout_secs: Option<u64>,
    pub supports_cancellation: bool,
    pub concurrency_policy: JobConcurrencyPolicySnapshot,
    pub registration_state: JobRegistrationStateSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobRequesterSnapshot {
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub device_id: Option<String>,
    pub role: JobRequesterRoleSnapshot,
    pub is_system: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobRunSnapshot {
    pub id: String,
    pub job_id: String,
    pub trigger_kind: JobTriggerKindSnapshot,
    pub requester: Option<JobRequesterSnapshot>,
    pub state: JobRunStateSnapshot,
    pub queued_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub finished_at_ms: Option<u64>,
    pub progress_percent: Option<f64>,
    pub progress_message: Option<String>,
    pub progress_detail_json: Option<Value>,
    pub heartbeat_at_ms: Option<u64>,
    pub supports_cancellation: bool,
    pub timeout_at_ms: Option<u64>,
    pub input_json: Option<Value>,
    pub result_summary_json: Option<Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobDefinitionConnectionSnapshot {
    pub total_count: u64,
    pub nodes: Vec<JobDefinitionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobRunConnectionSnapshot {
    pub total_count: u64,
    pub nodes: Vec<JobRunSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunJobNowPayloadSnapshot {
    pub disposition: JobRunDispositionSnapshot,
    pub run: JobRunSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobsSnapshot {
    pub jobs: JobDefinitionConnectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobRunsSnapshot {
    pub job_runs: JobRunConnectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobRunQuerySnapshot {
    pub job_run: Option<JobRunSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunJobNowSnapshot {
    pub run_job_now: RunJobNowPayloadSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum JobDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl JobsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, JobDecodeError> {
        decode_job_graphql_field_value(data, "jobs")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, JobDecodeError> {
        Ok(Self {
            jobs: decode_job_graphql_field(data, "jobs")?,
        })
    }
}

impl JobRunsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, JobDecodeError> {
        decode_job_graphql_field_value(data, "jobRuns")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, JobDecodeError> {
        Ok(Self {
            job_runs: decode_job_graphql_field(data, "jobRuns")?,
        })
    }
}

impl JobRunQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, JobDecodeError> {
        decode_job_graphql_field_value(data, "jobRun")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, JobDecodeError> {
        Ok(Self {
            job_run: decode_optional_job_graphql_field(data, "jobRun")?,
        })
    }
}

impl RunJobNowSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, JobDecodeError> {
        decode_job_graphql_field_value(data, "runJobNow")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, JobDecodeError> {
        Ok(Self {
            run_job_now: decode_job_graphql_field(data, "runJobNow")?,
        })
    }
}

fn decode_job_graphql_field<T>(data: &Value, field: &'static str) -> Result<T, JobDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_job_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| JobDecodeError::InvalidPayload { field, source })
}

fn decode_optional_job_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<Option<T>, JobDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_job_graphql_field_value(data, field)?;

    if payload.is_null() {
        return Ok(None);
    }

    serde_json::from_value(payload.clone())
        .map(Some)
        .map_err(|source| JobDecodeError::InvalidPayload { field, source })
}

fn decode_job_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, JobDecodeError> {
    data.get(field)
        .ok_or(JobDecodeError::MissingField { field })
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobEventSnapshot {
    pub kind: JobEventKindSnapshot,
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub job: JobSummarySnapshot,
    pub run: Option<JobRunSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedJobSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub job: JobSummarySnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedJobRun {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub run: JobRunSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum JobEventHistoryBatchError {
    #[error("GraphQL jobEventHistory response did not include jobEventHistory")]
    MissingJobEventHistory,
    #[error("invalid job event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct JobEventHistoryBatch {
    job_event_history: Value,
    events: Vec<JobEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct JobProjectionState {
    jobs: BTreeMap<String, ProjectedJobSummary>,
    runs: BTreeMap<String, ProjectedJobRun>,
    latest_sequence: Option<u64>,
}

impl JobEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, JobEventHistoryBatchError> {
        let job_event_history = data
            .get("jobEventHistory")
            .cloned()
            .ok_or(JobEventHistoryBatchError::MissingJobEventHistory)?;
        let events = serde_json::from_value::<Vec<JobEventSnapshot>>(job_event_history.clone())
            .map_err(JobEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            job_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<JobEventSnapshot>) {
        (self.job_event_history, self.events)
    }
}

impl JobProjectionState {
    pub fn replace_job(&mut self, job: JobSummarySnapshot) {
        self.jobs.insert(
            job.id.clone(),
            ProjectedJobSummary {
                sequence: 0,
                occurred_at_ms: 0,
                job,
            },
        );
    }

    pub fn replace_run(&mut self, run: JobRunSnapshot) {
        self.runs.insert(
            run.id.clone(),
            ProjectedJobRun {
                sequence: 0,
                occurred_at_ms: run_projection_time_ms(&run),
                run,
            },
        );
    }

    pub fn apply_event(&mut self, event: JobEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        let job_applied = self.apply_job(event.sequence, event.occurred_at_ms, event.job);
        let run_applied = event
            .run
            .map(|run| self.apply_run(event.sequence, event.occurred_at_ms, run))
            .unwrap_or(false);
        job_applied || run_applied
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = JobEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn job(&self, id: &str) -> Option<&ProjectedJobSummary> {
        self.jobs.get(id)
    }

    pub fn run(&self, id: &str) -> Option<&ProjectedJobRun> {
        self.runs.get(id)
    }

    pub fn jobs(&self) -> impl Iterator<Item = &ProjectedJobSummary> {
        self.jobs.values()
    }

    pub fn runs(&self) -> impl Iterator<Item = &ProjectedJobRun> {
        self.runs.values()
    }

    pub fn job_len(&self) -> usize {
        self.jobs.len()
    }

    pub fn run_len(&self) -> usize {
        self.runs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty() && self.runs.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }

    fn apply_job(&mut self, sequence: u64, occurred_at_ms: u64, job: JobSummarySnapshot) -> bool {
        if self
            .jobs
            .get(&job.id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.jobs.insert(
            job.id.clone(),
            ProjectedJobSummary {
                sequence,
                occurred_at_ms,
                job,
            },
        );
        true
    }

    fn apply_run(&mut self, sequence: u64, occurred_at_ms: u64, run: JobRunSnapshot) -> bool {
        if self
            .runs
            .get(&run.id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.runs.insert(
            run.id.clone(),
            ProjectedJobRun {
                sequence,
                occurred_at_ms,
                run,
            },
        );
        true
    }
}

fn run_projection_time_ms(run: &JobRunSnapshot) -> u64 {
    run.finished_at_ms
        .or(run.heartbeat_at_ms)
        .or(run.started_at_ms)
        .unwrap_or(run.queued_at_ms)
}
