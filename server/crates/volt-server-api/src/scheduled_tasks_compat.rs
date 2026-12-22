use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use tracing::warn;
use volt_model::common::time::TimestampMs;
use volt_model::jobs::{JobDefinition, JobRun, JobRunState, JobSchedule, JobWeekday};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::jobs::model::{JobFilter, JobRunFilter, JobsPage};

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

const TICKS_PER_SECOND: u64 = 10_000_000;
const TICKS_PER_MILLISECOND: u64 = 10_000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScheduledTasksQuery {
    #[serde(default, alias = "IsHidden")]
    is_hidden: Option<bool>,
    #[serde(default, alias = "IsEnabled")]
    is_enabled: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct TaskInfoResponse {
    name: String,
    state: &'static str,
    current_progress_percentage: Option<f64>,
    id: String,
    last_execution_result: Option<TaskResultResponse>,
    triggers: Vec<TaskTriggerInfoResponse>,
    description: Option<String>,
    category: &'static str,
    is_hidden: bool,
    key: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct TaskResultResponse {
    start_time_utc: String,
    end_time_utc: String,
    status: &'static str,
    name: String,
    key: String,
    id: String,
    error_message: Option<String>,
    long_error_message: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct TaskTriggerInfoResponse {
    r#type: &'static str,
    time_of_day_ticks: Option<u64>,
    interval_ticks: Option<u64>,
    day_of_week: Option<&'static str>,
    max_runtime_ticks: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct TaskTriggerInfoRequest {
    #[serde(rename = "Type", alias = "type")]
    trigger_type: String,
    #[serde(alias = "timeOfDayTicks")]
    time_of_day_ticks: Option<u64>,
    #[serde(alias = "intervalTicks")]
    interval_ticks: Option<u64>,
    #[serde(alias = "dayOfWeek")]
    day_of_week: Option<serde_json::Value>,
}

pub(crate) async fn tasks_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ScheduledTasksQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let enabled = query.is_enabled;
    if query.is_hidden == Some(true) {
        return (StatusCode::OK, Json(Vec::<TaskInfoResponse>::new())).into_response();
    }
    let filter = JobFilter {
        owner_kind: None,
        owner_id: None,
        enabled,
        registration_state: None,
    };
    let jobs = match state.app.jobs(&actor, filter, JobsPage::default()) {
        Ok(connection) => connection.nodes,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible scheduled tasks");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let tasks = jobs.into_iter().map(task_info_response).collect::<Vec<_>>();
    (StatusCode::OK, Json(tasks)).into_response()
}

pub(crate) async fn task_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(task_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let task = match task_for_id(&state, &actor, &task_id) {
        Ok(Some(task)) => task,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    (StatusCode::OK, Json(task_info_response(task))).into_response()
}

pub(crate) async fn start_task_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(task_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match task_for_id(&state, &actor, &task_id) {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    }
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state
        .app
        .run_job_now_with_action(&action, &actor, task_id.trim())
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, task_id, "failed to start jellyfin-compatible scheduled task");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub(crate) async fn stop_task_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(task_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match task_for_id(&state, &actor, &task_id) {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    }
    let Some(run) = running_run_for_task(&state, &actor, &task_id) else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state
        .app
        .cancel_job_run_with_action(&action, &actor, &run.id)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, task_id, run_id = %run.id, "failed to stop jellyfin-compatible scheduled task");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub(crate) async fn update_triggers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(task_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let triggers = match task_triggers_request_body(&body) {
        Ok(triggers) => triggers,
        Err(response) => return response,
    };
    match task_for_id(&state, &actor, &task_id) {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    }
    let schedule = match schedule_from_triggers(&triggers) {
        Ok(schedule) => schedule,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state
        .app
        .set_job_schedule_with_action(&action, &actor, task_id.trim(), schedule)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, task_id, "failed to update jellyfin-compatible scheduled task triggers");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn task_triggers_request_body(
    body: &[u8],
) -> std::result::Result<Vec<TaskTriggerInfoRequest>, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible scheduled task triggers body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn task_for_id(
    state: &ApiState,
    actor: &ActorContext,
    task_id: &str,
) -> std::result::Result<Option<JobDefinition>, Response> {
    state.app.job(actor, task_id.trim()).map_err(|error| {
        warn!(%error, task_id, "failed to load jellyfin-compatible scheduled task");
        StatusCode::FORBIDDEN.into_response()
    })
}

fn running_run_for_task(state: &ApiState, actor: &ActorContext, task_id: &str) -> Option<JobRun> {
    let filter = JobRunFilter {
        job_id: Some(task_id.trim().to_string()),
        state: Some(JobRunState::Running),
        trigger_kind: None,
    };
    state
        .app
        .job_runs(actor, filter, JobsPage::new(1, 0).ok()?)
        .ok()
        .and_then(|connection| connection.nodes.into_iter().next())
}

fn task_info_response(job: JobDefinition) -> TaskInfoResponse {
    TaskInfoResponse {
        name: job.display_name.clone(),
        state: task_state(&job),
        current_progress_percentage: None,
        id: job.id.clone(),
        last_execution_result: last_execution_result(&job),
        triggers: task_triggers(&job),
        description: job.description,
        category: "Volt",
        is_hidden: false,
        key: job.id,
    }
}

fn last_execution_result(job: &JobDefinition) -> Option<TaskResultResponse> {
    let started_at_ms = job.last_run_started_at_ms?;
    let finished_at_ms = job.last_run_finished_at_ms.unwrap_or(started_at_ms);
    let status = match job.last_run_state? {
        JobRunState::Succeeded => "Completed",
        JobRunState::Failed => "Failed",
        JobRunState::Cancelled | JobRunState::CancelRequested => "Cancelled",
        JobRunState::Queued | JobRunState::Running => return None,
    };
    Some(TaskResultResponse {
        start_time_utc: timestamp_to_rfc3339(started_at_ms),
        end_time_utc: timestamp_to_rfc3339(finished_at_ms),
        status,
        name: job.display_name.clone(),
        key: job.id.clone(),
        id: job.last_run_id.clone().unwrap_or_else(|| job.id.clone()),
        error_message: job.last_run_error_code.clone(),
        long_error_message: job.last_run_error_code.clone(),
    })
}

fn task_triggers(job: &JobDefinition) -> Vec<TaskTriggerInfoResponse> {
    let max_runtime_ticks = job.timeout_secs.map(|seconds| seconds * TICKS_PER_SECOND);
    match &job.schedule {
        JobSchedule::Manual => Vec::new(),
        JobSchedule::OnceAt { run_at_ms } => vec![TaskTriggerInfoResponse {
            r#type: "StartupTrigger",
            time_of_day_ticks: Some(run_at_ms * TICKS_PER_MILLISECOND),
            interval_ticks: None,
            day_of_week: None,
            max_runtime_ticks,
        }],
        JobSchedule::Interval { interval_secs, .. } => vec![TaskTriggerInfoResponse {
            r#type: "IntervalTrigger",
            time_of_day_ticks: None,
            interval_ticks: Some(interval_secs * TICKS_PER_SECOND),
            day_of_week: None,
            max_runtime_ticks,
        }],
        JobSchedule::Daily { hour, minute, .. } => vec![TaskTriggerInfoResponse {
            r#type: "DailyTrigger",
            time_of_day_ticks: Some(time_of_day_ticks(*hour, *minute)),
            interval_ticks: None,
            day_of_week: None,
            max_runtime_ticks,
        }],
        JobSchedule::Weekly {
            weekday,
            hour,
            minute,
            ..
        } => vec![TaskTriggerInfoResponse {
            r#type: "WeeklyTrigger",
            time_of_day_ticks: Some(time_of_day_ticks(*hour, *minute)),
            interval_ticks: None,
            day_of_week: Some(match weekday {
                volt_model::jobs::JobWeekday::Monday => "Monday",
                volt_model::jobs::JobWeekday::Tuesday => "Tuesday",
                volt_model::jobs::JobWeekday::Wednesday => "Wednesday",
                volt_model::jobs::JobWeekday::Thursday => "Thursday",
                volt_model::jobs::JobWeekday::Friday => "Friday",
                volt_model::jobs::JobWeekday::Saturday => "Saturday",
                volt_model::jobs::JobWeekday::Sunday => "Sunday",
            }),
            max_runtime_ticks,
        }],
    }
}

fn schedule_from_triggers(
    triggers: &[TaskTriggerInfoRequest],
) -> std::result::Result<JobSchedule, Response> {
    let Some(trigger) = triggers.first() else {
        return Ok(JobSchedule::Manual);
    };
    if triggers.len() > 1 {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    match trigger.trigger_type.trim().to_ascii_lowercase().as_str() {
        "intervaltrigger" => {
            let interval_ticks = trigger
                .interval_ticks
                .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
            Ok(JobSchedule::Interval {
                anchor_at_ms: TimestampMs::now().0,
                interval_secs: ticks_to_seconds(interval_ticks)?,
            })
        }
        "dailytrigger" => {
            let time_of_day_ticks = trigger
                .time_of_day_ticks
                .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
            let (hour, minute) = time_of_day(time_of_day_ticks)?;
            Ok(JobSchedule::Daily {
                hour,
                minute,
                timezone: "UTC".to_string(),
            })
        }
        "weeklytrigger" => {
            let time_of_day_ticks = trigger
                .time_of_day_ticks
                .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
            let (hour, minute) = time_of_day(time_of_day_ticks)?;
            Ok(JobSchedule::Weekly {
                weekday: parse_weekday(trigger.day_of_week.as_ref())?,
                hour,
                minute,
                timezone: "UTC".to_string(),
            })
        }
        _ => Err(StatusCode::BAD_REQUEST.into_response()),
    }
}

fn ticks_to_seconds(ticks: u64) -> std::result::Result<u64, Response> {
    if ticks == 0 || ticks % TICKS_PER_SECOND != 0 {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    Ok(ticks / TICKS_PER_SECOND)
}

fn time_of_day(ticks: u64) -> std::result::Result<(u8, u8), Response> {
    if ticks % TICKS_PER_SECOND != 0 {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let seconds = ticks / TICKS_PER_SECOND;
    if seconds >= 24 * 60 * 60 || seconds % 60 != 0 {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let hour = seconds / 3600;
    let minute = (seconds % 3600) / 60;
    Ok((hour as u8, minute as u8))
}

fn parse_weekday(value: Option<&serde_json::Value>) -> std::result::Result<JobWeekday, Response> {
    match value {
        Some(serde_json::Value::String(day)) => match day.trim().to_ascii_lowercase().as_str() {
            "monday" => Ok(JobWeekday::Monday),
            "tuesday" => Ok(JobWeekday::Tuesday),
            "wednesday" => Ok(JobWeekday::Wednesday),
            "thursday" => Ok(JobWeekday::Thursday),
            "friday" => Ok(JobWeekday::Friday),
            "saturday" => Ok(JobWeekday::Saturday),
            "sunday" => Ok(JobWeekday::Sunday),
            _ => Err(StatusCode::BAD_REQUEST.into_response()),
        },
        Some(serde_json::Value::Number(day)) => match day.as_u64() {
            Some(0) => Ok(JobWeekday::Sunday),
            Some(1) => Ok(JobWeekday::Monday),
            Some(2) => Ok(JobWeekday::Tuesday),
            Some(3) => Ok(JobWeekday::Wednesday),
            Some(4) => Ok(JobWeekday::Thursday),
            Some(5) => Ok(JobWeekday::Friday),
            Some(6) => Ok(JobWeekday::Saturday),
            _ => Err(StatusCode::BAD_REQUEST.into_response()),
        },
        _ => Err(StatusCode::BAD_REQUEST.into_response()),
    }
}

fn task_state(job: &JobDefinition) -> &'static str {
    match job.last_run_state {
        Some(JobRunState::Running) => "Running",
        Some(JobRunState::CancelRequested) => "Cancelling",
        _ => "Idle",
    }
}

fn time_of_day_ticks(hour: u8, minute: u8) -> u64 {
    (u64::from(hour) * 3600 + u64::from(minute) * 60) * TICKS_PER_SECOND
}

fn timestamp_to_rfc3339(timestamp_ms: u64) -> String {
    i64::try_from(timestamp_ms)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
