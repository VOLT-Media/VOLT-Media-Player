use std::sync::Arc;

use anyhow::anyhow;
use serde_json::json;
use tempfile::tempdir;
use volt_model::jobs::{
    JOB_UPDATED_TOPIC, JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobRunDisposition,
    JobRunState, JobSchedule,
};

use crate::audit::model::ActionContext;
use crate::audit::service::AuditService;
use crate::authz::model::ActorContext;
use crate::config::AppConfig;
use crate::event_bus::EventBus;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::store::JobLane;
use crate::persistence::assembly::DatastoreAssembly;
use crate::persistence::migrations::MigrationMode;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime};
use crate::retention::service::EventRetentionService;

use super::{
    EVENT_LOG_PRUNE_JOB_ID, EXECUTION_INFRASTRUCTURE_FAILURE_CODE, JobsService,
    insert_registration_tx, load_definition_state_tx, upsert_existing_registration_tx, write_lock,
};

fn jobs_service(root: &std::path::Path) -> anyhow::Result<JobsService> {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    let datastore_config = config.datastore_config(MigrationMode::Apply)?;
    let datastore = wait_for_sql(DatastoreAssembly::connect(datastore_config))?;
    Ok(JobsService::new(
        datastore.jobs_store(),
        AuditService::new(datastore.audit_store()),
        Arc::new(EventBus::default()),
        EventRetentionService::new(datastore.retention_store()),
        2,
    )?)
}

#[test]
fn builtin_event_log_prune_job_is_registered() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let job = service
        .get_job(EVENT_LOG_PRUNE_JOB_ID)?
        .ok_or_else(|| anyhow!("job not found"))?;
    assert_eq!(job.id, EVENT_LOG_PRUNE_JOB_ID);
    assert!(job.next_run_at_ms.is_some());
    Ok(())
}

#[test]
fn run_now_queues_a_job_and_coalesces_follow_up() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let actor = ActorContext::system();
    let action = ActionContext::system();
    let first = service.run_job_now(&action, &actor, EVENT_LOG_PRUNE_JOB_ID)?;
    assert_eq!(first.disposition, JobRunDisposition::StartedNew);

    mark_run_running(&service, &first.run.id)?;
    let second = service.run_job_now(&action, &actor, EVENT_LOG_PRUNE_JOB_ID)?;
    assert_eq!(second.disposition, JobRunDisposition::QueuedAfterCurrent);
    Ok(())
}

#[test]
fn startup_recovery_fails_inflight_runs() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let actor = ActorContext::system();
    let action = ActionContext::system();
    let first = service.run_job_now(&action, &actor, EVENT_LOG_PRUNE_JOB_ID)?;
    mark_run_running(&service, &first.run.id)?;
    service.perform_startup_recovery()?;
    let run = service
        .get_run(&first.run.id)?
        .ok_or_else(|| anyhow!("run not found"))?;
    assert_eq!(run.state, JobRunState::Failed);
    assert_eq!(run.error_code.as_deref(), Some("host_restarted"));
    Ok(())
}

#[test]
fn existing_registration_picks_up_schedule_changes() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let old_registration = JobRegistration::new(
        "test.schedule_refresh",
        "Old Schedule",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "test.schedule_refresh".to_string(),
        },
        JobSchedule::Manual,
    );
    service
        .inner
        .store
        .run_in_transaction("test_insert_registration", {
            let old_registration = old_registration.clone();
            move |tx| {
                let old_registration = old_registration.clone();
                Box::pin(async move {
                    insert_registration_tx(tx, &old_registration, None, 1_000).await?;
                    Ok(())
                })
            }
        })?;

    let updated_registration = JobRegistration {
        id: old_registration.id.clone(),
        display_name: "New Schedule".to_string(),
        description: Some("updated".to_string()),
        owner: old_registration.owner.clone(),
        schedule: JobSchedule::OnceAt { run_at_ms: 5_000 },
        enabled: true,
        timeout_secs: Some(90),
        supports_cancellation: true,
        concurrency_policy: JobConcurrencyPolicy::Singleton,
    };
    service
        .inner
        .store
        .run_in_transaction("test_upsert_existing_registration", {
            let updated_registration = updated_registration.clone();
            move |tx| {
                let updated_registration = updated_registration.clone();
                Box::pin(async move {
                    let existing_state = load_definition_state_tx(tx, &updated_registration.id)
                        .await?
                        .ok_or_else(|| anyhow!("existing registration missing"))?;
                    upsert_existing_registration_tx(
                        tx,
                        &updated_registration,
                        &existing_state,
                        1_000,
                    )
                    .await?;
                    Ok(())
                })
            }
        })?;

    let definition = service
        .get_job(&updated_registration.id)?
        .ok_or_else(|| anyhow!("updated registration missing"))?;
    assert_eq!(definition.display_name, "New Schedule");
    assert_eq!(
        definition.schedule,
        JobSchedule::OnceAt { run_at_ms: 5_000 }
    );
    assert_eq!(definition.next_run_at_ms, Some(5_000));
    Ok(())
}

#[test]
fn coalesced_run_now_records_audit_and_job_updated_event() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let actor = ActorContext::system();
    let action = ActionContext::system();
    let first = service.run_job_now(&action, &actor, EVENT_LOG_PRUNE_JOB_ID)?;
    mark_run_running(&service, &first.run.id)?;

    let audit_count_before = count_audit_rows(&service)?;
    let mut receiver = service.inner.event_bus.subscribe();
    let second = service.run_job_now(&action, &actor, EVENT_LOG_PRUNE_JOB_ID)?;

    assert_eq!(second.disposition, JobRunDisposition::QueuedAfterCurrent);
    assert_eq!(count_audit_rows(&service)?, audit_count_before + 1);
    let event = receiver.try_recv()?;
    assert_eq!(event.topic.0, JOB_UPDATED_TOPIC);
    Ok(())
}

#[test]
fn execution_error_recovery_terminalizes_runs_and_releases_concurrency() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    register_job(
        &service,
        JobRegistration::new(
            "test.transient_lock",
            "Transient Lock",
            JobOwner {
                kind: JobOwnerKind::FirstParty,
                owner_id: "volt-core".to_string(),
                family_key: "test.transient_lock".to_string(),
            },
            JobSchedule::Manual,
        ),
        Arc::new(NoopExecutor),
    )?;

    let actor = ActorContext::system();
    let action = ActionContext::system();
    let queued = service.run_job_now(&action, &actor, "test.transient_lock")?;
    let run = service
        .claim_next_queued_run(JobLane::OnRequest)?
        .ok_or_else(|| anyhow!("queued run was not claimed"))?;
    assert_eq!(queued.run.id, run.id);

    let recovered = service
        .fail_active_run_after_execution_error(&run, &anyhow!("forced execution failure"))?;
    assert!(recovered);

    let finalized = service
        .get_run(&run.id)?
        .ok_or_else(|| anyhow!("run missing after recovery"))?;
    assert_eq!(finalized.state, JobRunState::Failed);
    assert_eq!(
        finalized.error_code.as_deref(),
        Some(EXECUTION_INFRASTRUCTURE_FAILURE_CODE)
    );
    assert_eq!(
        service.inner.store.count_running_runs(JobLane::OnRequest)?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn jobs_may_block_and_a_panicking_job_is_recorded_as_failed() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    for (id, executor, state) in [
        (
            "test.blocking",
            Arc::new(BlockingExecutor) as Arc<dyn JobExecutor>,
            JobRunState::Succeeded,
        ),
        ("test.panic", Arc::new(PanickingExecutor), JobRunState::Failed),
    ] {
        let owner = JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: id.to_string(),
        };
        register_job(
            &service,
            JobRegistration::new(id, id, owner, JobSchedule::Manual),
            executor,
        )?;
        service.run_job_now(&ActionContext::system(), &ActorContext::system(), id)?;
        let run = service
            .claim_next_queued_run(JobLane::OnRequest)?
            .ok_or_else(|| anyhow!("queued run was not claimed"))?;
        service.execute_claimed_run(run.clone()).await;
        let run = service
            .get_run(&run.id)?
            .ok_or_else(|| anyhow!("run missing"))?;
        assert_eq!(run.state, state, "{id}: {:?}", run.error_code);
    }
    assert_eq!(
        service.inner.store.count_running_runs(JobLane::OnRequest)?,
        0
    );
    Ok(())
}

/// A library match keeps asking for its next run, which used to hold up everything that
/// was on a schedule.
#[test]
fn scheduled_jobs_do_not_wait_for_other_work() -> anyhow::Result<()> {
    let temp = tempdir()?;
    let service = jobs_service(temp.path())?;
    let (action, system) = (ActionContext::system(), ActorContext::system());
    let person = ActorContext {
        is_system: false,
        ..ActorContext::system()
    };
    let register = |id: &str, schedule| {
        let owner = JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: id.to_string(),
        };
        register_job(
            &service,
            JobRegistration::new(id, id, owner, schedule),
            Arc::new(NoopExecutor),
        )
    };
    for id in ["test.match", "test.cast", "test.probe", "test.asked"] {
        register(id, JobSchedule::Manual)?;
    }
    let every_minute = JobSchedule::Interval {
        anchor_at_ms: 1,
        interval_secs: 60,
    };
    register("test.watch_time", every_minute)?;
    for id in ["test.match", "test.cast", "test.probe"] {
        service.run_job_now(&action, &system, id)?;
    }

    let claim = |lane| -> anyhow::Result<String> {
        let run = service.claim_next_queued_run(lane)?;
        Ok(run.map_or_else(|| "nothing".to_string(), |run| run.job_id))
    };
    assert_eq!(claim(JobLane::Scheduled)?, "nothing");
    assert_eq!(claim(JobLane::OnRequest)?, "test.match");
    assert_eq!(claim(JobLane::OnRequest)?, "test.cast");

    // Every place for requested work is taken now.
    let due = service.enqueue_scheduled_run("test.watch_time", u64::MAX / 4)?;
    assert!(due.is_some());
    assert_eq!(
        service.inner.store.count_running_runs(JobLane::OnRequest)?,
        2
    );
    assert_eq!(
        service.inner.store.count_running_runs(JobLane::Scheduled)?,
        0
    );
    assert_eq!(claim(JobLane::Scheduled)?, "test.watch_time");
    assert_eq!(
        service.inner.store.count_running_runs(JobLane::Scheduled)?,
        1
    );

    // What a person asks for goes ahead of work the server gave itself.
    service.run_job_now(&action, &person, "test.asked")?;
    assert_eq!(claim(JobLane::OnRequest)?, "test.asked");
    assert_eq!(claim(JobLane::OnRequest)?, "test.probe");
    Ok(())
}

fn count_audit_rows(service: &JobsService) -> anyhow::Result<u64> {
    service
        .inner
        .store
        .run_in_transaction("test_count_audit_rows", move |tx| {
            Box::pin(async move {
                let count = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT COUNT(*) AS total_count FROM audit_log",
                    &[],
                )
                .await?
                .map(|row| row.i64("total_count"))
                .transpose()?
                .unwrap_or_default();
                Ok(u64::try_from(count)?)
            })
        })
}

fn mark_run_running(service: &JobsService, run_id: &str) -> anyhow::Result<()> {
    let run_id = run_id.to_string();
    service
        .inner
        .store
        .run_in_transaction("test_mark_run_running", move |tx| {
            let run_id = run_id.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE job_runs
                        SET state = 'running',
                            started_at_ms = queued_at_ms
                      WHERE job_run_id = {}",
                    &[SqlArg::Text(run_id)],
                )
                .await?;
                Ok(())
            })
        })
}

fn register_job(
    service: &JobsService,
    registration: JobRegistration,
    executor: Arc<dyn JobExecutor>,
) -> anyhow::Result<()> {
    write_lock(&service.inner.registry).insert(RegisteredJob {
        registration: registration.clone(),
        executor,
    });
    let seed_from_topic = None::<&str>;
    service.upsert_registration(&registration, seed_from_topic)?;
    Ok(())
}

#[derive(Debug)]
struct NoopExecutor;

impl JobExecutor for NoopExecutor {
    fn execute(&self, _context: &super::JobRunContext) -> anyhow::Result<JobExecutionOutcome> {
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "executor completed"
        })))
    }
}

/// Creates a blocking HTTP client, which is not allowed on an async worker.
#[derive(Debug)]
struct BlockingExecutor;

impl JobExecutor for BlockingExecutor {
    fn execute(&self, _context: &super::JobRunContext) -> anyhow::Result<JobExecutionOutcome> {
        reqwest::blocking::Client::builder().build()?;
        Ok(JobExecutionOutcome::succeeded(json!({})))
    }
}

#[derive(Debug)]
struct PanickingExecutor;

impl JobExecutor for PanickingExecutor {
    fn execute(&self, _context: &super::JobRunContext) -> anyhow::Result<JobExecutionOutcome> {
        panic!("test panic")
    }
}
