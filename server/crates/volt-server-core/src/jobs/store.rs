use std::str::FromStr;

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use volt_model::identity::access::Role;
use volt_model::identity::ids::{DeviceId, SessionId, UserId};
use volt_model::jobs::{
    JobConcurrencyPolicy, JobDefinition, JobOwner, JobOwnerKind, JobRegistrationState,
    JobRequester, JobRun, JobRunState, JobSchedule, JobTriggerKind,
};

use crate::jobs::model::{JobFilter, JobRunFilter, JobsPage, PendingTrigger, StoredJobDefinition};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

/// Scheduled jobs have places of their own to run in, so a backup or the record of what
/// people watched never waits for a large library to be scanned and matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobLane {
    Scheduled,
    /// Started by a person or by other work on the server.
    OnRequest,
}

impl JobLane {
    pub(crate) const ALL: [Self; 2] = [Self::Scheduled, Self::OnRequest];

    /// The rows of `job_runs` in this lane.
    pub(crate) fn condition(self) -> &'static str {
        match self {
            Self::Scheduled => "trigger_kind = 'schedule'",
            Self::OnRequest => "trigger_kind <> 'schedule'",
        }
    }
}

#[derive(Clone)]
pub struct JobsStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for JobsStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("JobsStore").finish_non_exhaustive()
    }
}

impl JobsStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn run_in_transaction<T, F>(&self, op_name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, op_name, op).await })
    }

    pub fn latest_event_occurrence(&self, topic: &str) -> Result<Option<u64>> {
        let store = self.clone();
        let topic = topic.to_string();
        wait_for_sql(async move { store.latest_event_occurrence_async(topic).await })
    }

    async fn latest_event_occurrence_async(&self, topic: String) -> Result<Option<u64>> {
        SqlRuntime::fetch_optional(
            self.datastore.read_exec(),
            "SELECT occurred_at_ms
               FROM event_log
              WHERE topic = {}
              ORDER BY occurred_at_ms DESC
              LIMIT 1",
            &[SqlArg::Text(topic)],
        )
        .await?
        .map(|row| u64_col(&row, "occurred_at_ms"))
        .transpose()
    }

    pub fn get_definition(&self, id: &str) -> Result<Option<JobDefinition>> {
        let store = self.clone();
        let id = id.to_string();
        wait_for_sql(async move { load_definition(&store.datastore, &id).await })
    }

    pub fn get_run(&self, id: &str) -> Result<Option<JobRun>> {
        let store = self.clone();
        let id = id.to_string();
        wait_for_sql(async move { load_run(&store.datastore, &id).await })
    }

    pub fn list_definitions(
        &self,
        filter: &JobFilter,
        page: JobsPage,
    ) -> Result<(Vec<JobDefinition>, u64)> {
        let store = self.clone();
        let filter = filter.clone();
        wait_for_sql(async move { store.list_definitions_async(filter, page).await })
    }

    async fn list_definitions_async(
        &self,
        filter: JobFilter,
        page: JobsPage,
    ) -> Result<(Vec<JobDefinition>, u64)> {
        let (where_sql, args) = job_definition_filter_sql(&filter);
        let count_sql = format!("SELECT COUNT(*) AS total_count FROM job_definitions {where_sql}");
        let total_count = SqlRuntime::fetch_optional(self.datastore.read_exec(), &count_sql, &args)
            .await?
            .map(|row| row.i64("total_count"))
            .transpose()?
            .unwrap_or(0);

        let mut page_args = args;
        page_args.push(SqlArg::I64(i64::from(page.limit)));
        page_args.push(SqlArg::I64(i64::from(page.offset)));
        let query_sql = format!(
            "SELECT *
               FROM job_definitions
               {where_sql}
              ORDER BY job_id ASC
              LIMIT {{}} OFFSET {{}}"
        );
        let rows =
            SqlRuntime::fetch_all(self.datastore.read_exec(), &query_sql, &page_args).await?;
        let definitions = rows
            .iter()
            .map(map_definition_row)
            .collect::<Result<Vec<_>>>()?;
        Ok((
            definitions,
            u64::try_from(total_count).context("job definition count is negative")?,
        ))
    }

    pub fn list_runs(&self, filter: &JobRunFilter, page: JobsPage) -> Result<(Vec<JobRun>, u64)> {
        let store = self.clone();
        let filter = filter.clone();
        wait_for_sql(async move { store.list_runs_async(filter, page).await })
    }

    async fn list_runs_async(
        &self,
        filter: JobRunFilter,
        page: JobsPage,
    ) -> Result<(Vec<JobRun>, u64)> {
        let (where_sql, args) = job_run_filter_sql(&filter);
        let count_sql = format!("SELECT COUNT(*) AS total_count FROM job_runs {where_sql}");
        let total_count = SqlRuntime::fetch_optional(self.datastore.read_exec(), &count_sql, &args)
            .await?
            .map(|row| row.i64("total_count"))
            .transpose()?
            .unwrap_or(0);

        let mut page_args = args;
        page_args.push(SqlArg::I64(i64::from(page.limit)));
        page_args.push(SqlArg::I64(i64::from(page.offset)));
        let query_sql = format!(
            "SELECT *
               FROM job_runs
               {where_sql}
              ORDER BY queued_at_ms DESC, job_run_id DESC
              LIMIT {{}} OFFSET {{}}"
        );
        let rows =
            SqlRuntime::fetch_all(self.datastore.read_exec(), &query_sql, &page_args).await?;
        let runs = rows.iter().map(map_run_row).collect::<Result<Vec<_>>>()?;
        Ok((
            runs,
            u64::try_from(total_count).context("job run count is negative")?,
        ))
    }

    pub fn list_due_job_ids(&self, now_ms: u64, limit: u32) -> Result<Vec<String>> {
        let store = self.clone();
        wait_for_sql(async move {
            let now_ms = i64::try_from(now_ms).context("now_ms does not fit in SQL integer")?;
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                "SELECT job_id
                   FROM job_definitions
                  WHERE registration_state = 'registered'
                    AND next_run_at_ms IS NOT NULL
                    AND next_run_at_ms <= {}
                  ORDER BY next_run_at_ms ASC, job_id ASC
                  LIMIT {}",
                &[SqlArg::I64(now_ms), SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(|row| row.text("job_id")).collect()
        })
    }

    pub(crate) fn count_running_runs(&self, lane: JobLane) -> Result<u32> {
        let store = self.clone();
        let sql = format!(
            "SELECT COUNT(*) AS total_count
               FROM job_runs
              WHERE state IN ('running', 'cancel_requested')
                AND {}",
            lane.condition()
        );
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                &sql,
                &[],
            )
            .await?
            .map(|row| row.i64("total_count"))
            .transpose()?
            .unwrap_or(0);
            u32::try_from(count).context("running job count is negative or too large")
        })
    }
}

async fn load_definition(
    datastore: &StoreDatastore,
    job_id: &str,
) -> Result<Option<JobDefinition>> {
    SqlRuntime::fetch_optional(
        datastore.read_exec(),
        "SELECT * FROM job_definitions WHERE job_id = {}",
        &[SqlArg::Text(job_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_definition_row)
    .transpose()
}

async fn load_run(datastore: &StoreDatastore, run_id: &str) -> Result<Option<JobRun>> {
    SqlRuntime::fetch_optional(
        datastore.read_exec(),
        "SELECT * FROM job_runs WHERE job_run_id = {}",
        &[SqlArg::Text(run_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_run_row)
    .transpose()
}

pub(crate) fn map_definition_row(row: &SqlRow) -> Result<JobDefinition> {
    Ok(map_definition_state_row(row)?.definition)
}

pub(crate) fn map_definition_state_row(row: &SqlRow) -> Result<StoredJobDefinition> {
    let pending_trigger_kind = row.opt_text("coalesced_trigger_kind")?;
    let pending_trigger = pending_trigger_kind
        .map(|kind| {
            Ok::<PendingTrigger, anyhow::Error>(PendingTrigger {
                trigger_kind: parse_job_trigger_kind(&kind)?,
                requester: map_requester(
                    row.opt_text("coalesced_requester_user_id")?,
                    row.opt_text("coalesced_requester_session_id")?,
                    row.opt_text("coalesced_requester_device_id")?,
                    row.opt_text("coalesced_requester_role")?,
                    row.opt_bool("coalesced_requester_is_system")?,
                )?,
                input_json: parse_optional_json(row.opt_text("coalesced_input_json")?)?,
            })
        })
        .transpose()?;

    let stored_schedule: StoredSchedule = serde_json::from_str(&row.text("schedule_json")?)?;
    Ok(StoredJobDefinition {
        schedule_customized: stored_schedule.customized,
        definition: JobDefinition {
            id: row.text("job_id")?,
            display_name: row.text("display_name")?,
            description: row.opt_text("description")?,
            owner: JobOwner {
                kind: parse_job_owner_kind(&row.text("owner_kind")?)?,
                owner_id: row.text("owner_id")?,
                family_key: row.text("family_key")?,
            },
            schedule: stored_schedule.schedule,
            enabled: row.bool("enabled")?,
            deferred_until_ms: opt_u64_col(row, "deferred_until_ms")?,
            next_run_at_ms: opt_u64_col(row, "next_run_at_ms")?,
            last_run_id: row.opt_text("last_run_id")?,
            last_run_state: row
                .opt_text("last_run_state")?
                .map(|value| parse_job_run_state(&value))
                .transpose()?,
            last_run_started_at_ms: opt_u64_col(row, "last_run_started_at_ms")?,
            last_run_finished_at_ms: opt_u64_col(row, "last_run_finished_at_ms")?,
            last_run_error_code: row.opt_text("last_run_error_code")?,
            timeout_secs: opt_u64_col(row, "timeout_secs")?,
            supports_cancellation: row.bool("supports_cancellation")?,
            concurrency_policy: parse_job_concurrency_policy(&row.text("concurrency_policy")?)?,
            registration_state: parse_job_registration_state(&row.text("registration_state")?)?,
        },
        pending_trigger,
    })
}

pub(crate) fn map_run_row(row: &SqlRow) -> Result<JobRun> {
    Ok(JobRun {
        id: row.text("job_run_id")?,
        job_id: row.text("job_id")?,
        trigger_kind: parse_job_trigger_kind(&row.text("trigger_kind")?)?,
        requester: map_requester(
            row.opt_text("requester_user_id")?,
            row.opt_text("requester_session_id")?,
            row.opt_text("requester_device_id")?,
            row.opt_text("requester_role")?,
            Some(row.bool("requester_is_system")?),
        )?,
        state: parse_job_run_state(&row.text("state")?)?,
        queued_at_ms: u64_col(row, "queued_at_ms")?,
        started_at_ms: opt_u64_col(row, "started_at_ms")?,
        finished_at_ms: opt_u64_col(row, "finished_at_ms")?,
        progress_percent: row.opt_f64("progress_percent")?,
        progress_message: row.opt_text("progress_message")?,
        progress_detail_json: parse_optional_json(row.opt_text("progress_detail_json")?)?,
        heartbeat_at_ms: opt_u64_col(row, "heartbeat_at_ms")?,
        supports_cancellation: row.bool("supports_cancellation")?,
        timeout_at_ms: opt_u64_col(row, "timeout_at_ms")?,
        input_json: parse_optional_json(row.opt_text("input_json")?)?,
        result_summary_json: parse_optional_json(row.opt_text("result_summary_json")?)?,
        error_code: row.opt_text("error_code")?,
        error_message: row.opt_text("error_message")?,
    })
}

fn map_requester(
    user_id: Option<String>,
    session_id: Option<String>,
    device_id: Option<String>,
    role: Option<String>,
    is_system: Option<bool>,
) -> Result<Option<JobRequester>> {
    let Some(role) = role else {
        return Ok(None);
    };

    Ok(Some(JobRequester {
        user_id: user_id
            .map(|value| UserId::from_str(&value))
            .transpose()
            .map_err(anyhow::Error::from)?,
        session_id: session_id
            .map(|value| SessionId::from_str(&value))
            .transpose()
            .map_err(anyhow::Error::from)?,
        device_id: device_id
            .map(|value| DeviceId::from_str(&value))
            .transpose()
            .map_err(anyhow::Error::from)?,
        role: parse_role(&role)?,
        is_system: is_system.unwrap_or_default(),
    }))
}

fn parse_optional_json(value: Option<String>) -> Result<Option<Value>> {
    value
        .map(|value| serde_json::from_str(&value).map_err(anyhow::Error::from))
        .transpose()
}

/// The `schedule_json` column. Rows written before `customized` existed read as built-in.
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSchedule {
    #[serde(flatten)]
    schedule: JobSchedule,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    customized: bool,
}

pub(crate) fn schedule_json(schedule: &JobSchedule, customized: bool) -> Result<String> {
    Ok(serde_json::to_string(&StoredSchedule {
        schedule: schedule.clone(),
        customized,
    })?)
}

fn parse_role(value: &str) -> Result<Role> {
    match value {
        "anonymous" => Ok(Role::Anonymous),
        "user" => Ok(Role::User),
        "operator" => Ok(Role::Operator),
        "admin" => Ok(Role::Admin),
        other => Err(anyhow!("unknown role {other}")),
    }
}

fn parse_job_owner_kind(value: &str) -> Result<JobOwnerKind> {
    match value {
        "first_party" => Ok(JobOwnerKind::FirstParty),
        "plugin" => Ok(JobOwnerKind::Plugin),
        other => Err(anyhow!("unknown job owner kind {other}")),
    }
}

fn parse_job_registration_state(value: &str) -> Result<JobRegistrationState> {
    match value {
        "registered" => Ok(JobRegistrationState::Registered),
        "unregistered" => Ok(JobRegistrationState::Unregistered),
        other => Err(anyhow!("unknown job registration state {other}")),
    }
}

fn parse_job_concurrency_policy(value: &str) -> Result<JobConcurrencyPolicy> {
    match value {
        "singleton" => Ok(JobConcurrencyPolicy::Singleton),
        other => Err(anyhow!("unknown job concurrency policy {other}")),
    }
}

fn parse_job_trigger_kind(value: &str) -> Result<JobTriggerKind> {
    match value {
        "manual" => Ok(JobTriggerKind::Manual),
        "schedule" => Ok(JobTriggerKind::Schedule),
        "domain_mutation" => Ok(JobTriggerKind::DomainMutation),
        "startup_recovery" => Ok(JobTriggerKind::StartupRecovery),
        "plugin" => Ok(JobTriggerKind::Plugin),
        other => Err(anyhow!("unknown job trigger kind {other}")),
    }
}

fn parse_job_run_state(value: &str) -> Result<JobRunState> {
    match value {
        "queued" => Ok(JobRunState::Queued),
        "running" => Ok(JobRunState::Running),
        "succeeded" => Ok(JobRunState::Succeeded),
        "failed" => Ok(JobRunState::Failed),
        "cancel_requested" => Ok(JobRunState::CancelRequested),
        "cancelled" => Ok(JobRunState::Cancelled),
        other => Err(anyhow!("unknown job run state {other}")),
    }
}

fn u64_col(row: &SqlRow, column: &str) -> Result<u64> {
    u64::try_from(row.i64(column)?).with_context(|| format!("{column} is negative"))
}

fn opt_u64_col(row: &SqlRow, column: &str) -> Result<Option<u64>> {
    row.opt_i64(column)?
        .map(|value| u64::try_from(value).with_context(|| format!("{column} is negative")))
        .transpose()
}

fn job_definition_filter_sql(filter: &JobFilter) -> (String, Vec<SqlArg>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    if let Some(owner_kind) = filter.owner_kind {
        clauses.push("owner_kind = {}".to_string());
        params.push(SqlArg::Text(owner_kind.as_str().to_string()));
    }
    if let Some(owner_id) = &filter.owner_id {
        clauses.push("owner_id = {}".to_string());
        params.push(SqlArg::Text(owner_id.clone()));
    }
    if let Some(enabled) = filter.enabled {
        clauses.push("enabled = {}".to_string());
        params.push(SqlArg::I64(enabled as i64));
    }
    if let Some(registration_state) = filter.registration_state {
        clauses.push("registration_state = {}".to_string());
        params.push(SqlArg::Text(registration_state.as_str().to_string()));
    }
    if clauses.is_empty() {
        (String::new(), params)
    } else {
        (format!("WHERE {}", clauses.join(" AND ")), params)
    }
}

fn job_run_filter_sql(filter: &JobRunFilter) -> (String, Vec<SqlArg>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    if let Some(job_id) = &filter.job_id {
        clauses.push("job_id = {}".to_string());
        params.push(SqlArg::Text(job_id.clone()));
    }
    if let Some(state) = filter.state {
        clauses.push("state = {}".to_string());
        params.push(SqlArg::Text(state.as_str().to_string()));
    }
    if let Some(trigger_kind) = filter.trigger_kind {
        clauses.push("trigger_kind = {}".to_string());
        params.push(SqlArg::Text(trigger_kind.as_str().to_string()));
    }
    if clauses.is_empty() {
        (String::new(), params)
    } else {
        (format!("WHERE {}", clauses.join(" AND ")), params)
    }
}
