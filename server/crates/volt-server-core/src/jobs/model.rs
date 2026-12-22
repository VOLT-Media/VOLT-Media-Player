use anyhow::{Result, anyhow, bail};
use chrono::{Datelike, LocalResult, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{Value, json};
use volt_model::jobs::{
    JobConcurrencyPolicy, JobDefinition, JobOwner, JobOwnerKind, JobRegistrationState,
    JobRequester, JobRun, JobRunDisposition, JobRunState, JobSchedule, JobTriggerKind, JobWeekday,
};

pub const MAX_JOBS_PAGE_LIMIT: u32 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsPage {
    pub limit: u32,
    pub offset: u32,
}

impl JobsPage {
    pub fn new(limit: u32, offset: u32) -> Result<Self> {
        if limit == 0 {
            bail!("limit must be positive");
        }
        if limit > MAX_JOBS_PAGE_LIMIT {
            bail!("limit must not exceed {MAX_JOBS_PAGE_LIMIT}");
        }
        Ok(Self { limit, offset })
    }
}

impl Default for JobsPage {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobFilter {
    pub owner_kind: Option<JobOwnerKind>,
    pub owner_id: Option<String>,
    pub enabled: Option<bool>,
    pub registration_state: Option<JobRegistrationState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobRunFilter {
    pub job_id: Option<String>,
    pub state: Option<JobRunState>,
    pub trigger_kind: Option<JobTriggerKind>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobEventFilter {
    pub job_id: Option<String>,
    pub job_run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobConnection {
    pub nodes: Vec<JobDefinition>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobRunConnection {
    pub nodes: Vec<JobRun>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunJobNowResult {
    pub run: JobRun,
    pub disposition: JobRunDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeferJobInput {
    pub id: String,
    pub until_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRegistration {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub owner: JobOwner,
    pub schedule: JobSchedule,
    pub enabled: bool,
    pub timeout_secs: Option<u64>,
    pub supports_cancellation: bool,
    pub concurrency_policy: JobConcurrencyPolicy,
}

impl JobRegistration {
    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        owner: JobOwner,
        schedule: JobSchedule,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            description: None,
            owner,
            schedule,
            enabled: true,
            timeout_secs: Some(3600),
            supports_cancellation: false,
            concurrency_policy: JobConcurrencyPolicy::Singleton,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobExecutionOutcome {
    Succeeded {
        result_summary_json: Value,
    },
    Failed {
        error_code: String,
        error_message: String,
        result_summary_json: Option<Value>,
    },
    Cancelled {
        result_summary_json: Option<Value>,
    },
}

impl JobExecutionOutcome {
    pub fn succeeded(result_summary_json: Value) -> Self {
        Self::Succeeded {
            result_summary_json: ensure_object(result_summary_json),
        }
    }

    pub fn failed(
        error_code: impl Into<String>,
        error_message: impl Into<String>,
        result_summary_json: Option<Value>,
    ) -> Self {
        Self::Failed {
            error_code: error_code.into(),
            error_message: error_message.into(),
            result_summary_json: result_summary_json.map(ensure_object),
        }
    }

    pub fn cancelled(result_summary_json: Option<Value>) -> Self {
        Self::Cancelled {
            result_summary_json: result_summary_json.map(ensure_object),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingTrigger {
    pub trigger_kind: JobTriggerKind,
    pub requester: Option<JobRequester>,
    pub input_json: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoredJobDefinition {
    pub definition: JobDefinition,
    /// Someone chose this schedule, so the built-in one no longer replaces it.
    pub schedule_customized: bool,
    pub pending_trigger: Option<PendingTrigger>,
}

pub(crate) fn next_run_at_ms(
    schedule: &JobSchedule,
    enabled: bool,
    registration_state: JobRegistrationState,
    deferred_until_ms: Option<u64>,
    last_run_finished_at_ms: Option<u64>,
    has_active_run: bool,
    now_ms: u64,
) -> Result<Option<u64>> {
    if registration_state != JobRegistrationState::Registered || has_active_run {
        return Ok(None);
    }

    let base = if enabled {
        compute_schedule_due_at(schedule, last_run_finished_at_ms, now_ms)?
    } else {
        None
    };

    Ok(match (base, deferred_until_ms) {
        (None, _) => None,
        (Some(base), None) => Some(base),
        (Some(base), Some(until_ms)) => Some(base.max(until_ms)),
    })
}

pub(crate) fn requester_from_system() -> JobRequester {
    JobRequester {
        user_id: None,
        session_id: None,
        device_id: None,
        role: volt_model::identity::access::Role::Admin,
        is_system: true,
    }
}

pub(crate) fn ensure_object(value: Value) -> Value {
    if value.is_object() {
        value
    } else {
        json!({ "message": value.to_string() })
    }
}

fn compute_schedule_due_at(
    schedule: &JobSchedule,
    last_run_finished_at_ms: Option<u64>,
    now_ms: u64,
) -> Result<Option<u64>> {
    match schedule {
        JobSchedule::Manual => Ok(None),
        JobSchedule::OnceAt { run_at_ms } => {
            if last_run_finished_at_ms.is_some() {
                Ok(None)
            } else {
                Ok(Some(*run_at_ms))
            }
        }
        JobSchedule::Interval {
            anchor_at_ms,
            interval_secs,
        } => {
            if *interval_secs == 0 {
                bail!("interval schedule must be positive");
            }

            let interval_ms = interval_secs.saturating_mul(1000);
            let floor_ms = last_run_finished_at_ms.unwrap_or(now_ms);
            if floor_ms < *anchor_at_ms {
                return Ok(Some(*anchor_at_ms));
            }

            let elapsed_ms = floor_ms.saturating_sub(*anchor_at_ms);
            let periods = elapsed_ms / interval_ms;
            Ok(Some(
                anchor_at_ms.saturating_add((periods + 1) * interval_ms),
            ))
        }
        JobSchedule::Daily {
            hour,
            minute,
            timezone,
        } => next_daily_occurrence(*hour, *minute, timezone, now_ms),
        JobSchedule::Weekly {
            weekday,
            hour,
            minute,
            timezone,
        } => next_weekly_occurrence(*weekday, *hour, *minute, timezone, now_ms),
    }
}

fn next_daily_occurrence(hour: u8, minute: u8, timezone: &str, now_ms: u64) -> Result<Option<u64>> {
    let tz: Tz = timezone
        .parse()
        .map_err(|_| anyhow!("invalid timezone {timezone}"))?;
    if hour > 23 || minute > 59 {
        bail!("invalid daily schedule time");
    }
    let now = utc_datetime(now_ms)?;
    let local = now.with_timezone(&tz);
    let today = local.date_naive();
    let today_occurrence = resolve_local_datetime(tz, today, hour, minute)?;
    if today_occurrence.timestamp_millis() as u64 > now_ms {
        return Ok(Some(today_occurrence.timestamp_millis() as u64));
    }

    let tomorrow = today
        .succ_opt()
        .ok_or_else(|| anyhow!("daily schedule date overflow"))?;
    Ok(Some(
        resolve_local_datetime(tz, tomorrow, hour, minute)?.timestamp_millis() as u64,
    ))
}

fn next_weekly_occurrence(
    weekday: JobWeekday,
    hour: u8,
    minute: u8,
    timezone: &str,
    now_ms: u64,
) -> Result<Option<u64>> {
    let tz: Tz = timezone
        .parse()
        .map_err(|_| anyhow!("invalid timezone {timezone}"))?;
    if hour > 23 || minute > 59 {
        bail!("invalid weekly schedule time");
    }

    let now = utc_datetime(now_ms)?;
    let local = now.with_timezone(&tz);
    let today = local.date_naive();
    let target_weekday = weekday_number(weekday);

    for delta in 0..8_i64 {
        let candidate_day = today
            .checked_add_signed(chrono::TimeDelta::days(delta))
            .ok_or_else(|| anyhow!("weekly schedule date overflow"))?;
        if candidate_day.weekday().number_from_monday() != target_weekday {
            continue;
        }

        let candidate = resolve_local_datetime(tz, candidate_day, hour, minute)?;
        if candidate.timestamp_millis() as u64 > now_ms {
            return Ok(Some(candidate.timestamp_millis() as u64));
        }
    }

    Err(anyhow!("failed to compute weekly schedule"))
}

fn resolve_local_datetime(
    tz: Tz,
    day: chrono::NaiveDate,
    hour: u8,
    minute: u8,
) -> Result<chrono::DateTime<Tz>> {
    let naive = day
        .and_hms_opt(hour as u32, minute as u32, 0)
        .ok_or_else(|| anyhow!("invalid local datetime"))?;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(value) => Ok(value),
        LocalResult::Ambiguous(first, _) => Ok(first),
        LocalResult::None => {
            for extra_hour in 1..=3_u32 {
                let Some(next) =
                    day.and_hms_opt((hour as u32 + extra_hour).min(23), minute as u32, 0)
                else {
                    continue;
                };
                if let LocalResult::Single(value) | LocalResult::Ambiguous(value, _) =
                    tz.from_local_datetime(&next)
                {
                    return Ok(value);
                }
            }
            Err(anyhow!("local time does not exist in timezone"))
        }
    }
}

fn utc_datetime(timestamp_ms: u64) -> Result<chrono::DateTime<Utc>> {
    Utc.timestamp_millis_opt(timestamp_ms as i64)
        .single()
        .ok_or_else(|| anyhow!("invalid timestamp {timestamp_ms}"))
}

fn weekday_number(weekday: JobWeekday) -> u32 {
    match weekday {
        JobWeekday::Monday => 1,
        JobWeekday::Tuesday => 2,
        JobWeekday::Wednesday => 3,
        JobWeekday::Thursday => 4,
        JobWeekday::Friday => 5,
        JobWeekday::Saturday => 6,
        JobWeekday::Sunday => 7,
    }
}

#[cfg(test)]
mod tests {
    use volt_model::common::time::TimestampMs;

    use super::{JobsPage, MAX_JOBS_PAGE_LIMIT, next_run_at_ms};
    use volt_model::jobs::{JobRegistrationState, JobSchedule, JobWeekday};

    #[test]
    fn interval_schedule_uses_anchor_and_interval() -> anyhow::Result<()> {
        let next = next_run_at_ms(
            &JobSchedule::Interval {
                anchor_at_ms: 1_000,
                interval_secs: 60,
            },
            true,
            JobRegistrationState::Registered,
            None,
            Some(61_000),
            false,
            61_000,
        )?;
        assert_eq!(next, Some(121_000));
        Ok(())
    }

    #[test]
    fn daily_schedule_requires_timezone() -> anyhow::Result<()> {
        let next = next_run_at_ms(
            &JobSchedule::Daily {
                hour: 9,
                minute: 15,
                timezone: "America/Denver".to_string(),
            },
            true,
            JobRegistrationState::Registered,
            None,
            None,
            false,
            1_710_000_000_000,
        )?;
        assert!(next.is_some());
        Ok(())
    }

    #[test]
    fn weekly_schedule_finds_next_matching_day() -> anyhow::Result<()> {
        let next = next_run_at_ms(
            &JobSchedule::Weekly {
                weekday: JobWeekday::Friday,
                hour: 10,
                minute: 0,
                timezone: "UTC".to_string(),
            },
            true,
            JobRegistrationState::Registered,
            None,
            None,
            false,
            1_710_000_000_000,
        )?;
        assert!(next.is_some());
        Ok(())
    }

    #[test]
    fn disabled_jobs_do_not_compute_next_run() -> anyhow::Result<()> {
        let next = next_run_at_ms(
            &JobSchedule::Interval {
                anchor_at_ms: TimestampMs::now().0,
                interval_secs: 60,
            },
            false,
            JobRegistrationState::Registered,
            None,
            None,
            false,
            TimestampMs::now().0,
        )?;
        assert_eq!(next, None);
        Ok(())
    }

    #[test]
    fn jobs_page_rejects_limits_above_the_cap() {
        let error = JobsPage::new(MAX_JOBS_PAGE_LIMIT + 1, 0).expect_err("page limit should fail");
        assert!(error.to_string().contains("limit must not exceed 500"));
    }
}
