use async_graphql::{Enum, InputObject, Json, SimpleObject};

use crate::audit::types::ConnectionPageInput;
use crate::long::Long;

use volt_model::jobs::{
    JobConcurrencyPolicy, JobDefinition, JobEventKind, JobOwner, JobOwnerKind,
    JobRegistrationState, JobRequester, JobRun, JobRunDisposition, JobRunState, JobSchedule,
    JobTriggerKind, JobWeekday,
};
use volt_server_core::jobs::model::{
    DeferJobInput, JobConnection, JobEventFilter, JobFilter, JobRunConnection, JobRunFilter,
    JobsPage, MAX_JOBS_PAGE_LIMIT, RunJobNowResult,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobOwnerKindType {
    FirstParty,
    Plugin,
}

impl From<JobOwnerKind> for JobOwnerKindType {
    fn from(value: JobOwnerKind) -> Self {
        match value {
            JobOwnerKind::FirstParty => Self::FirstParty,
            JobOwnerKind::Plugin => Self::Plugin,
        }
    }
}

impl From<JobOwnerKindType> for JobOwnerKind {
    fn from(value: JobOwnerKindType) -> Self {
        match value {
            JobOwnerKindType::FirstParty => Self::FirstParty,
            JobOwnerKindType::Plugin => Self::Plugin,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobWeekdayType {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl From<JobWeekdayType> for JobWeekday {
    fn from(value: JobWeekdayType) -> Self {
        match value {
            JobWeekdayType::Monday => Self::Monday,
            JobWeekdayType::Tuesday => Self::Tuesday,
            JobWeekdayType::Wednesday => Self::Wednesday,
            JobWeekdayType::Thursday => Self::Thursday,
            JobWeekdayType::Friday => Self::Friday,
            JobWeekdayType::Saturday => Self::Saturday,
            JobWeekdayType::Sunday => Self::Sunday,
        }
    }
}

impl From<JobWeekday> for JobWeekdayType {
    fn from(value: JobWeekday) -> Self {
        match value {
            JobWeekday::Monday => Self::Monday,
            JobWeekday::Tuesday => Self::Tuesday,
            JobWeekday::Wednesday => Self::Wednesday,
            JobWeekday::Thursday => Self::Thursday,
            JobWeekday::Friday => Self::Friday,
            JobWeekday::Saturday => Self::Saturday,
            JobWeekday::Sunday => Self::Sunday,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobScheduleKindType {
    Manual,
    OnceAt,
    Interval,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobConcurrencyPolicyType {
    Singleton,
}

impl From<JobConcurrencyPolicy> for JobConcurrencyPolicyType {
    fn from(_: JobConcurrencyPolicy) -> Self {
        Self::Singleton
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobRegistrationStateType {
    Registered,
    Unregistered,
}

impl From<JobRegistrationState> for JobRegistrationStateType {
    fn from(value: JobRegistrationState) -> Self {
        match value {
            JobRegistrationState::Registered => Self::Registered,
            JobRegistrationState::Unregistered => Self::Unregistered,
        }
    }
}

impl From<JobRegistrationStateType> for JobRegistrationState {
    fn from(value: JobRegistrationStateType) -> Self {
        match value {
            JobRegistrationStateType::Registered => Self::Registered,
            JobRegistrationStateType::Unregistered => Self::Unregistered,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobTriggerKindType {
    Manual,
    Schedule,
    DomainMutation,
    StartupRecovery,
    Plugin,
}

impl From<JobTriggerKind> for JobTriggerKindType {
    fn from(value: JobTriggerKind) -> Self {
        match value {
            JobTriggerKind::Manual => Self::Manual,
            JobTriggerKind::Schedule => Self::Schedule,
            JobTriggerKind::DomainMutation => Self::DomainMutation,
            JobTriggerKind::StartupRecovery => Self::StartupRecovery,
            JobTriggerKind::Plugin => Self::Plugin,
        }
    }
}

impl From<JobTriggerKindType> for JobTriggerKind {
    fn from(value: JobTriggerKindType) -> Self {
        match value {
            JobTriggerKindType::Manual => Self::Manual,
            JobTriggerKindType::Schedule => Self::Schedule,
            JobTriggerKindType::DomainMutation => Self::DomainMutation,
            JobTriggerKindType::StartupRecovery => Self::StartupRecovery,
            JobTriggerKindType::Plugin => Self::Plugin,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobRunStateType {
    Queued,
    Running,
    Succeeded,
    Failed,
    CancelRequested,
    Cancelled,
}

impl From<JobRunState> for JobRunStateType {
    fn from(value: JobRunState) -> Self {
        match value {
            JobRunState::Queued => Self::Queued,
            JobRunState::Running => Self::Running,
            JobRunState::Succeeded => Self::Succeeded,
            JobRunState::Failed => Self::Failed,
            JobRunState::CancelRequested => Self::CancelRequested,
            JobRunState::Cancelled => Self::Cancelled,
        }
    }
}

impl From<JobRunStateType> for JobRunState {
    fn from(value: JobRunStateType) -> Self {
        match value {
            JobRunStateType::Queued => Self::Queued,
            JobRunStateType::Running => Self::Running,
            JobRunStateType::Succeeded => Self::Succeeded,
            JobRunStateType::Failed => Self::Failed,
            JobRunStateType::CancelRequested => Self::CancelRequested,
            JobRunStateType::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobRunDispositionType {
    StartedNew,
    ReturnedActive,
    QueuedAfterCurrent,
}

impl From<JobRunDisposition> for JobRunDispositionType {
    fn from(value: JobRunDisposition) -> Self {
        match value {
            JobRunDisposition::StartedNew => Self::StartedNew,
            JobRunDisposition::ReturnedActive => Self::ReturnedActive,
            JobRunDisposition::QueuedAfterCurrent => Self::QueuedAfterCurrent,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum JobEventKindType {
    JobRegistered,
    JobUpdated,
    JobRunQueued,
    JobRunStarted,
    JobRunProgressed,
    JobRunCompleted,
    JobRunFailed,
    JobRunCancelled,
}

impl From<JobEventKind> for JobEventKindType {
    fn from(value: JobEventKind) -> Self {
        match value {
            JobEventKind::JobRegistered => Self::JobRegistered,
            JobEventKind::JobUpdated => Self::JobUpdated,
            JobEventKind::JobRunQueued => Self::JobRunQueued,
            JobEventKind::JobRunStarted => Self::JobRunStarted,
            JobEventKind::JobRunProgressed => Self::JobRunProgressed,
            JobEventKind::JobRunCompleted => Self::JobRunCompleted,
            JobEventKind::JobRunFailed => Self::JobRunFailed,
            JobEventKind::JobRunCancelled => Self::JobRunCancelled,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobOwnerType {
    pub kind: JobOwnerKindType,
    pub owner_id: String,
    pub family_key: String,
}

impl From<JobOwner> for JobOwnerType {
    fn from(value: JobOwner) -> Self {
        Self {
            kind: value.kind.into(),
            owner_id: value.owner_id,
            family_key: value.family_key,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobRequesterType {
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub device_id: Option<String>,
    pub role: crate::identity::types::RoleType,
    pub is_system: bool,
}

impl From<JobRequester> for JobRequesterType {
    fn from(value: JobRequester) -> Self {
        Self {
            user_id: value.user_id.map(|id| id.to_string()),
            session_id: value.session_id.map(|id| id.to_string()),
            device_id: value.device_id.map(|id| id.to_string()),
            role: value.role.into(),
            is_system: value.is_system,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobScheduleType {
    pub kind: JobScheduleKindType,
    pub once_at_ms: Option<Long>,
    pub anchor_at_ms: Option<Long>,
    pub interval_secs: Option<u64>,
    pub weekday: Option<JobWeekdayType>,
    pub hour: Option<i32>,
    pub minute: Option<i32>,
    pub timezone: Option<String>,
}

impl From<JobSchedule> for JobScheduleType {
    fn from(value: JobSchedule) -> Self {
        match value {
            JobSchedule::Manual => Self {
                kind: JobScheduleKindType::Manual,
                once_at_ms: None,
                anchor_at_ms: None,
                interval_secs: None,
                weekday: None,
                hour: None,
                minute: None,
                timezone: None,
            },
            JobSchedule::OnceAt { run_at_ms } => Self {
                kind: JobScheduleKindType::OnceAt,
                once_at_ms: Some(Long(run_at_ms)),
                anchor_at_ms: None,
                interval_secs: None,
                weekday: None,
                hour: None,
                minute: None,
                timezone: None,
            },
            JobSchedule::Interval {
                anchor_at_ms,
                interval_secs,
            } => Self {
                kind: JobScheduleKindType::Interval,
                once_at_ms: None,
                anchor_at_ms: Some(Long(anchor_at_ms)),
                interval_secs: Some(interval_secs),
                weekday: None,
                hour: None,
                minute: None,
                timezone: None,
            },
            JobSchedule::Daily {
                hour,
                minute,
                timezone,
            } => Self {
                kind: JobScheduleKindType::Daily,
                once_at_ms: None,
                anchor_at_ms: None,
                interval_secs: None,
                weekday: None,
                hour: Some(hour as i32),
                minute: Some(minute as i32),
                timezone: Some(timezone),
            },
            JobSchedule::Weekly {
                weekday,
                hour,
                minute,
                timezone,
            } => Self {
                kind: JobScheduleKindType::Weekly,
                once_at_ms: None,
                anchor_at_ms: None,
                interval_secs: None,
                weekday: Some(weekday.into()),
                hour: Some(hour as i32),
                minute: Some(minute as i32),
                timezone: Some(timezone),
            },
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobDefinitionType {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub owner: JobOwnerType,
    pub schedule: JobScheduleType,
    pub enabled: bool,
    pub deferred_until_ms: Option<Long>,
    pub next_run_at_ms: Option<Long>,
    pub last_run_id: Option<String>,
    pub last_run_state: Option<JobRunStateType>,
    pub last_run_started_at_ms: Option<Long>,
    pub last_run_finished_at_ms: Option<Long>,
    pub last_run_error_code: Option<String>,
    pub timeout_secs: Option<u64>,
    pub supports_cancellation: bool,
    pub concurrency_policy: JobConcurrencyPolicyType,
    pub registration_state: JobRegistrationStateType,
}

impl From<JobDefinition> for JobDefinitionType {
    fn from(value: JobDefinition) -> Self {
        Self {
            id: value.id,
            display_name: value.display_name,
            description: value.description,
            owner: value.owner.into(),
            schedule: value.schedule.into(),
            enabled: value.enabled,
            deferred_until_ms: value.deferred_until_ms.map(Long),
            next_run_at_ms: value.next_run_at_ms.map(Long),
            last_run_id: value.last_run_id,
            last_run_state: value.last_run_state.map(Into::into),
            last_run_started_at_ms: value.last_run_started_at_ms.map(Long),
            last_run_finished_at_ms: value.last_run_finished_at_ms.map(Long),
            last_run_error_code: value.last_run_error_code,
            timeout_secs: value.timeout_secs,
            supports_cancellation: value.supports_cancellation,
            concurrency_policy: value.concurrency_policy.into(),
            registration_state: value.registration_state.into(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobRunType {
    pub id: String,
    pub job_id: String,
    pub trigger_kind: JobTriggerKindType,
    pub requester: Option<JobRequesterType>,
    pub state: JobRunStateType,
    pub queued_at_ms: Long,
    pub started_at_ms: Option<Long>,
    pub finished_at_ms: Option<Long>,
    pub progress_percent: Option<f64>,
    pub progress_message: Option<String>,
    pub progress_detail_json: Option<Json<serde_json::Value>>,
    pub heartbeat_at_ms: Option<Long>,
    pub supports_cancellation: bool,
    pub timeout_at_ms: Option<Long>,
    pub input_json: Option<Json<serde_json::Value>>,
    pub result_summary_json: Option<Json<serde_json::Value>>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl From<JobRun> for JobRunType {
    fn from(value: JobRun) -> Self {
        Self {
            id: value.id,
            job_id: value.job_id,
            trigger_kind: value.trigger_kind.into(),
            requester: value.requester.map(Into::into),
            state: value.state.into(),
            queued_at_ms: Long(value.queued_at_ms),
            started_at_ms: value.started_at_ms.map(Long),
            finished_at_ms: value.finished_at_ms.map(Long),
            progress_percent: value.progress_percent,
            progress_message: value.progress_message,
            progress_detail_json: value.progress_detail_json.map(Json),
            heartbeat_at_ms: value.heartbeat_at_ms.map(Long),
            supports_cancellation: value.supports_cancellation,
            timeout_at_ms: value.timeout_at_ms.map(Long),
            input_json: value.input_json.map(Json),
            result_summary_json: value.result_summary_json.map(Json),
            error_code: value.error_code,
            error_message: value.error_message,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobConnectionType {
    pub nodes: Vec<JobDefinitionType>,
    pub total_count: u64,
}

impl From<JobConnection> for JobConnectionType {
    fn from(value: JobConnection) -> Self {
        Self {
            nodes: value.nodes.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobRunConnectionType {
    pub nodes: Vec<JobRunType>,
    pub total_count: u64,
}

impl From<JobRunConnection> for JobRunConnectionType {
    fn from(value: JobRunConnection) -> Self {
        Self {
            nodes: value.nodes.into_iter().map(Into::into).collect(),
            total_count: value.total_count,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct RunJobNowResultType {
    pub run: JobRunType,
    pub disposition: JobRunDispositionType,
}

impl From<RunJobNowResult> for RunJobNowResultType {
    fn from(value: RunJobNowResult) -> Self {
        Self {
            run: value.run.into(),
            disposition: value.disposition.into(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobEventType {
    pub kind: JobEventKindType,
    pub job: JobDefinitionType,
    pub run: Option<JobRunType>,
    pub sequence: Long,
    pub occurred_at_ms: Long,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobFilterInput {
    pub owner_kind: Option<JobOwnerKindType>,
    pub owner_id: Option<String>,
    pub enabled: Option<bool>,
    pub registration_state: Option<JobRegistrationStateType>,
}

impl From<JobFilterInput> for JobFilter {
    fn from(value: JobFilterInput) -> Self {
        Self {
            owner_kind: value.owner_kind.map(Into::into),
            owner_id: value.owner_id,
            enabled: value.enabled,
            registration_state: value.registration_state.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobRunFilterInput {
    pub job_id: Option<String>,
    pub state: Option<JobRunStateType>,
    pub trigger_kind: Option<JobTriggerKindType>,
}

impl From<JobRunFilterInput> for JobRunFilter {
    fn from(value: JobRunFilterInput) -> Self {
        Self {
            job_id: value.job_id,
            state: value.state.map(Into::into),
            trigger_kind: value.trigger_kind.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobEventFilterInput {
    pub job_id: Option<String>,
    pub job_run_id: Option<String>,
}

impl From<JobEventFilterInput> for JobEventFilter {
    fn from(value: JobEventFilterInput) -> Self {
        Self {
            job_id: value.job_id,
            job_run_id: value.job_run_id,
        }
    }
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct JobEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<JobEventFilterInput>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct DeferJobInputType {
    pub id: String,
    pub until_ms: Long,
}

impl From<DeferJobInputType> for DeferJobInput {
    fn from(value: DeferJobInputType) -> Self {
        Self {
            id: value.id,
            until_ms: value.until_ms.0,
        }
    }
}

pub fn parse_jobs_page_input(
    value: Option<ConnectionPageInput>,
) -> Result<JobsPage, async_graphql::Error> {
    let default = JobsPage::default();
    match value {
        None => Ok(default),
        Some(value) => {
            let limit = value.limit.unwrap_or(default.limit as i32);
            let offset = value.offset.unwrap_or(default.offset as i32);
            if limit <= 0 {
                return Err(async_graphql::Error::new("limit must be positive"));
            }
            if limit > MAX_JOBS_PAGE_LIMIT as i32 {
                return Err(async_graphql::Error::new(format!(
                    "limit must not exceed {MAX_JOBS_PAGE_LIMIT}"
                )));
            }
            if offset < 0 {
                return Err(async_graphql::Error::new("offset must be non-negative"));
            }
            JobsPage::new(limit as u32, offset as u32)
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        }
    }
}
