use serde::{Deserialize, Serialize};

use crate::identity::access::Role;
use crate::identity::ids::{DeviceId, SessionId, UserId};

pub const JOB_REGISTERED_TOPIC: &str = "jobs.job_registered";
pub const JOB_UPDATED_TOPIC: &str = "jobs.job_updated";
pub const JOB_RUN_QUEUED_TOPIC: &str = "jobs.job_run_queued";
pub const JOB_RUN_STARTED_TOPIC: &str = "jobs.job_run_started";
pub const JOB_RUN_PROGRESS_TOPIC: &str = "jobs.job_run_progressed";
pub const JOB_RUN_COMPLETED_TOPIC: &str = "jobs.job_run_completed";
pub const JOB_RUN_FAILED_TOPIC: &str = "jobs.job_run_failed";
pub const JOB_RUN_CANCELLED_TOPIC: &str = "jobs.job_run_cancelled";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOwnerKind {
    FirstParty,
    Plugin,
}

impl JobOwnerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstParty => "first_party",
            Self::Plugin => "plugin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOwner {
    pub kind: JobOwnerKind,
    pub owner_id: String,
    pub family_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobWeekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl JobWeekday {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Monday => "monday",
            Self::Tuesday => "tuesday",
            Self::Wednesday => "wednesday",
            Self::Thursday => "thursday",
            Self::Friday => "friday",
            Self::Saturday => "saturday",
            Self::Sunday => "sunday",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobSchedule {
    Manual,
    OnceAt {
        run_at_ms: u64,
    },
    Interval {
        anchor_at_ms: u64,
        interval_secs: u64,
    },
    Daily {
        hour: u8,
        minute: u8,
        timezone: String,
    },
    Weekly {
        weekday: JobWeekday,
        hour: u8,
        minute: u8,
        timezone: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobConcurrencyPolicy {
    Singleton,
}

impl JobConcurrencyPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Singleton => "singleton",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRegistrationState {
    Registered,
    Unregistered,
}

impl JobRegistrationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Unregistered => "unregistered",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobTriggerKind {
    Manual,
    Schedule,
    DomainMutation,
    StartupRecovery,
    Plugin,
}

impl JobTriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Schedule => "schedule",
            Self::DomainMutation => "domain_mutation",
            Self::StartupRecovery => "startup_recovery",
            Self::Plugin => "plugin",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRunState {
    Queued,
    Running,
    Succeeded,
    Failed,
    CancelRequested,
    Cancelled,
}

impl JobRunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::CancelRequested => "cancel_requested",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRunDisposition {
    StartedNew,
    ReturnedActive,
    QueuedAfterCurrent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobEventKind {
    JobRegistered,
    JobUpdated,
    JobRunQueued,
    JobRunStarted,
    JobRunProgressed,
    JobRunCompleted,
    JobRunFailed,
    JobRunCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRequester {
    pub user_id: Option<UserId>,
    pub session_id: Option<SessionId>,
    pub device_id: Option<DeviceId>,
    pub role: Role,
    pub is_system: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobDefinition {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub owner: JobOwner,
    pub schedule: JobSchedule,
    pub enabled: bool,
    pub deferred_until_ms: Option<u64>,
    pub next_run_at_ms: Option<u64>,
    pub last_run_id: Option<String>,
    pub last_run_state: Option<JobRunState>,
    pub last_run_started_at_ms: Option<u64>,
    pub last_run_finished_at_ms: Option<u64>,
    pub last_run_error_code: Option<String>,
    pub timeout_secs: Option<u64>,
    pub supports_cancellation: bool,
    pub concurrency_policy: JobConcurrencyPolicy,
    pub registration_state: JobRegistrationState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRun {
    pub id: String,
    pub job_id: String,
    pub trigger_kind: JobTriggerKind,
    pub requester: Option<JobRequester>,
    pub state: JobRunState,
    pub queued_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub finished_at_ms: Option<u64>,
    pub progress_percent: Option<f64>,
    pub progress_message: Option<String>,
    pub progress_detail_json: Option<serde_json::Value>,
    pub heartbeat_at_ms: Option<u64>,
    pub supports_cancellation: bool,
    pub timeout_at_ms: Option<u64>,
    pub input_json: Option<serde_json::Value>,
    pub result_summary_json: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRegistered {
    pub job: JobDefinition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobUpdated {
    pub job: JobDefinition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunQueued {
    pub job: JobDefinition,
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunStarted {
    pub job: JobDefinition,
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunProgressed {
    pub job: JobDefinition,
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunCompleted {
    pub job: JobDefinition,
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunFailed {
    pub job: JobDefinition,
    pub run: JobRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRunCancelled {
    pub job: JobDefinition,
    pub run: JobRun,
}
