use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tracing::warn;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::jobs::{
    JOB_RUN_CANCELLED_TOPIC, JOB_RUN_COMPLETED_TOPIC, JOB_RUN_FAILED_TOPIC, JOB_RUN_PROGRESS_TOPIC,
    JOB_RUN_QUEUED_TOPIC, JOB_RUN_STARTED_TOPIC, JOB_UPDATED_TOPIC, JobDefinition,
    JobRegistrationState, JobRun, JobRunCancelled, JobRunCompleted, JobRunDisposition,
    JobRunFailed, JobRunProgressed, JobRunQueued, JobRunStarted, JobRunState, JobSchedule,
    JobTriggerKind, JobUpdated,
};

use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
    AuditTargetRef,
};
use crate::audit::service::AuditService;
use crate::authz::model::ActorContext;
use crate::event_bus::EventBus;
use crate::jobs::model::{
    DeferJobInput, JobConnection, JobExecutionOutcome, JobFilter, JobRegistration,
    JobRunConnection, JobsPage, PendingTrigger, RunJobNowResult, StoredJobDefinition,
    ensure_object, next_run_at_ms, requester_from_system,
};
use crate::jobs::registry::{JobRegistry, RegisteredJob};
use crate::jobs::store::{
    JobLane, JobsStore, map_definition_row, map_definition_state_row, map_run_row, schedule_json,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};
use crate::retention::service::EventRetentionService;

mod builtins;

#[cfg(test)]
use builtins::EVENT_LOG_PRUNE_JOB_ID;
use builtins::event_log_prune_registered_job;

const EXECUTION_INFRASTRUCTURE_FAILURE_CODE: &str = "execution_infrastructure_failed";
const EXECUTION_RECOVERY_RETRY_ATTEMPTS: usize = 3;
const EXECUTION_RECOVERY_RETRY_DELAY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct JobsService {
    inner: Arc<JobsInner>,
}

#[derive(Debug)]
struct JobsInner {
    store: Arc<JobsStore>,
    audit: AuditService,
    event_bus: Arc<EventBus>,
    retention: EventRetentionService,
    registry: RwLock<JobRegistry>,
    max_concurrent_runs: u32,
}

#[derive(Debug, Clone)]
pub struct JobRunContext {
    service: JobsService,
    job_id: String,
    job_run_id: String,
    trigger_kind: JobTriggerKind,
    requester: Option<volt_model::jobs::JobRequester>,
    input_json: Option<Value>,
    timeout_at_ms: Option<u64>,
}

impl JobRunContext {
    pub fn set_progress(
        &self,
        percent: Option<f64>,
        message: Option<String>,
        detail_json: Option<Value>,
    ) -> Result<()> {
        self.service
            .record_progress(&self.job_run_id, percent, message, detail_json)
    }

    pub fn is_cancel_requested(&self) -> Result<bool> {
        self.service.is_cancel_requested(&self.job_run_id)
    }

    pub fn deadline_exceeded(&self) -> bool {
        self.timeout_at_ms
            .is_some_and(|timeout_at_ms| TimestampMs::now().0 >= timeout_at_ms)
    }

    pub fn heartbeat(&self) -> Result<()> {
        self.service.record_heartbeat(&self.job_run_id)
    }

    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    pub fn job_run_id(&self) -> &str {
        &self.job_run_id
    }

    pub fn trigger_kind(&self) -> JobTriggerKind {
        self.trigger_kind
    }

    pub fn requester(&self) -> Option<&volt_model::jobs::JobRequester> {
        self.requester.as_ref()
    }

    pub fn input_json(&self) -> Option<&Value> {
        self.input_json.as_ref()
    }
}

impl JobsService {
    pub fn new(
        store: Arc<JobsStore>,
        audit: AuditService,
        event_bus: Arc<EventBus>,
        retention: EventRetentionService,
        max_concurrent_runs: u32,
    ) -> Result<Self> {
        let service = Self {
            inner: Arc::new(JobsInner {
                store,
                audit,
                event_bus,
                retention,
                registry: RwLock::new(JobRegistry::default()),
                max_concurrent_runs,
            }),
        };
        service.register_builtin_jobs()?;
        Ok(service)
    }

    pub fn list_jobs(&self, filter: JobFilter, page: JobsPage) -> Result<JobConnection> {
        let (nodes, total_count) = self.inner.store.list_definitions(&filter, page)?;
        Ok(JobConnection { nodes, total_count })
    }

    pub fn get_job(&self, id: &str) -> Result<Option<JobDefinition>> {
        self.inner.store.get_definition(id)
    }

    pub fn list_runs(
        &self,
        filter: crate::jobs::model::JobRunFilter,
        page: JobsPage,
    ) -> Result<JobRunConnection> {
        let (nodes, total_count) = self.inner.store.list_runs(&filter, page)?;
        Ok(JobRunConnection { nodes, total_count })
    }

    pub fn get_run(&self, id: &str) -> Result<Option<JobRun>> {
        self.inner.store.get_run(id)
    }

    pub fn can_actor_view_run(&self, actor: &ActorContext, run_id: &str) -> Result<bool> {
        let Some(run) = self.get_run(run_id)? else {
            return Ok(false);
        };
        Ok(run.requester.as_ref().is_some_and(|requester| {
            actor
                .user_id()
                .is_some_and(|id| requester.user_id == Some(id))
                || actor
                    .session_id()
                    .is_some_and(|id| requester.session_id == Some(id))
        }))
    }

    pub fn run_job_now(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<RunJobNowResult> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let job_id = job_id.to_string();
        let (result, events) = self
            .inner
            .store
            .run_in_transaction("run_job_now", move |tx| {
                let action_context = action_context.clone();
                let actor = actor.clone();
                let job_id = job_id.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    let Some(definition_state) = load_definition_state_tx(tx, &job_id).await?
                    else {
                        bail!("job not found");
                    };
                    if definition_state.definition.registration_state
                        != JobRegistrationState::Registered
                    {
                        bail!("job is not registered");
                    }

                    if let Some(active_run) = load_active_run_tx(tx, &job_id).await? {
                        if active_run.state == JobRunState::Queued
                            || definition_state.pending_trigger.is_some()
                        {
                            return Ok((
                                RunJobNowResult {
                                    run: active_run,
                                    disposition: JobRunDisposition::ReturnedActive,
                                },
                                Vec::new(),
                            ));
                        }

                        persist_pending_trigger_tx(
                            tx,
                            &job_id,
                            Some(PendingTrigger {
                                trigger_kind: JobTriggerKind::Manual,
                                requester: Some(actor_requester(&actor)),
                                input_json: None,
                            }),
                            now_ms,
                        )
                        .await?;
                        let updated = load_definition_tx(tx, &job_id)
                            .await?
                            .ok_or_else(|| anyhow!("job not found after queuing follow-up run"))?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_UPDATED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(JobUpdated {
                                job: updated.clone(),
                            })?,
                        )
                        .await?;
                        insert_audit_log_row_tx(
                            tx,
                            &event,
                            &job_control_audit_row(
                                &action_context,
                                &actor,
                                "run_job_now",
                                &job_id,
                                Some(active_run.id.as_str()),
                                json!({
                                "job_id": job_id.clone(),
                                "job_run_id": active_run.id.clone(),
                                "disposition": "queued_after_current",
                                }),
                            ),
                        )
                        .await?;
                        return Ok((
                            RunJobNowResult {
                                run: active_run,
                                disposition: JobRunDisposition::QueuedAfterCurrent,
                            },
                            vec![event],
                        ));
                    }

                    let run = insert_run_tx(
                        tx,
                        &definition_state.definition,
                        JobTriggerKind::Manual,
                        Some(actor_requester(&actor)),
                        None,
                        now_ms,
                    )
                    .await?;
                    update_definition_active_state_tx(tx, &definition_state.definition, now_ms)
                        .await?;
                    let event = insert_event_log_row_tx(
                        tx,
                        JOB_RUN_QUEUED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(JobRunQueued {
                            job: definition_state.definition.clone(),
                            run: run.clone(),
                        })?,
                    )
                    .await?;
                    insert_audit_log_row_tx(
                        tx,
                        &event,
                        &job_control_audit_row(
                            &action_context,
                            &actor,
                            "run_job_now",
                            &job_id,
                            Some(run.id.as_str()),
                            json!({
                                "job_id": job_id.clone(),
                                "job_run_id": run.id.clone(),
                                "disposition": "started_new",
                            }),
                        ),
                    )
                    .await?;

                    Ok((
                        RunJobNowResult {
                            run,
                            disposition: JobRunDisposition::StartedNew,
                        },
                        vec![event],
                    ))
                })
            })?;
        self.publish_events(events)?;
        Ok(result)
    }

    pub fn defer_job(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: DeferJobInput,
    ) -> Result<JobDefinition> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let (updated, events) = self
            .inner
            .store
            .run_in_transaction("defer_job", move |tx| {
                let action_context = action_context.clone();
                let actor = actor.clone();
                let input = input.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    let Some(definition_state) = load_definition_state_tx(tx, &input.id).await?
                    else {
                        bail!("job not found");
                    };
                    if matches!(definition_state.definition.schedule, JobSchedule::Manual) {
                        bail!("manual jobs cannot be deferred");
                    }
                    update_definition_schedule_state_tx(
                        tx,
                        &definition_state,
                        Some(input.until_ms),
                        definition_state.definition.enabled,
                        now_ms,
                    )
                    .await?;
                    let updated = load_definition_tx(tx, &input.id)
                        .await?
                        .ok_or_else(|| anyhow!("job not found after deferral"))?;
                    let event = insert_event_log_row_tx(
                        tx,
                        JOB_UPDATED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(JobUpdated {
                            job: updated.clone(),
                        })?,
                    )
                    .await?;
                    insert_audit_log_row_tx(
                        tx,
                        &event,
                        &job_control_audit_row(
                            &action_context,
                            &actor,
                            "defer_job",
                            &updated.id,
                            None,
                            json!({
                                "job_id": updated.id.clone(),
                                "deferred_until_ms": updated.deferred_until_ms,
                            }),
                        ),
                    )
                    .await?;
                    Ok((updated, vec![event]))
                })
            })?;
        self.publish_events(events)?;
        Ok(updated)
    }

    pub fn clear_job_deferral(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.set_job_deferral(action_context, actor, job_id, None)
    }

    pub fn set_job_schedule(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
        schedule: JobSchedule,
    ) -> Result<JobDefinition> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let job_id = job_id.to_string();
        let (updated, events) =
            self.inner
                .store
                .run_in_transaction("set_job_schedule", move |tx| {
                    let action_context = action_context.clone();
                    let actor = actor.clone();
                    let job_id = job_id.clone();
                    let schedule = schedule.clone();
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let Some(definition_state) = load_definition_state_tx(tx, &job_id).await?
                        else {
                            bail!("job not found");
                        };
                        update_definition_schedule_tx(
                            tx,
                            &definition_state,
                            &schedule,
                            true,
                            definition_state.definition.deferred_until_ms,
                            definition_state.definition.enabled,
                            now_ms,
                        )
                        .await?;
                        let updated = load_definition_tx(tx, &job_id)
                            .await?
                            .ok_or_else(|| anyhow!("job not found after schedule update"))?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_UPDATED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(JobUpdated {
                                job: updated.clone(),
                            })?,
                        )
                        .await?;
                        insert_audit_log_row_tx(
                            tx,
                            &event,
                            &job_control_audit_row(
                                &action_context,
                                &actor,
                                "set_job_schedule",
                                &updated.id,
                                None,
                                json!({ "job_id": updated.id.clone() }),
                            ),
                        )
                        .await?;
                        Ok((updated, vec![event]))
                    })
                })?;
        self.publish_events(events)?;
        Ok(updated)
    }

    pub fn enable_job(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.set_job_enabled(action_context, actor, job_id, true)
    }

    pub fn disable_job(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.set_job_enabled(action_context, actor, job_id, false)
    }

    pub fn cancel_job_run(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        run_id: &str,
    ) -> Result<JobRun> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let run_id = run_id.to_string();
        let (updated_run, events) =
            self.inner
                .store
                .run_in_transaction("cancel_job_run", move |tx| {
                    let action_context = action_context.clone();
                    let actor = actor.clone();
                    let run_id = run_id.clone();
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let Some((definition_state, run)) =
                            load_run_with_definition_tx(tx, &run_id).await?
                        else {
                            bail!("job run not found");
                        };
                        if !run.supports_cancellation {
                            bail!("job run does not support cancellation");
                        }

                        let (updated_run, mut events) = match run.state {
                            JobRunState::Queued => {
                                update_run_terminal_tx(
                                    tx,
                                    &definition_state.definition,
                                    &run,
                                    JobExecutionOutcome::cancelled(Some(json!({
                                        "message": "queued run cancelled before start",
                                    }))),
                                    now_ms,
                                    false,
                                )
                                .await?
                            }
                            JobRunState::Running => {
                                SqlRuntime::execute(
                                    SqlExec::Tx(tx),
                                    "UPDATE job_runs
                                        SET state = 'cancel_requested'
                                      WHERE job_run_id = {}",
                                    &[SqlArg::Text(run_id.clone())],
                                )
                                .await?;
                                let updated_run = load_run_tx(tx, &run_id)
                                    .await?
                                    .ok_or_else(|| anyhow!("job run disappeared"))?;
                                (updated_run, Vec::new())
                            }
                            JobRunState::CancelRequested => bail!("cancellation already requested"),
                            _ => bail!("job run is not cancellable in its current state"),
                        };

                        if let Some(event) = events.first() {
                            insert_audit_log_row_tx(
                                tx,
                                event,
                                &job_control_audit_row(
                                    &action_context,
                                    &actor,
                                    "cancel_job_run",
                                    &definition_state.definition.id,
                                    Some(updated_run.id.as_str()),
                                    json!({
                                        "job_id": definition_state.definition.id.clone(),
                                        "job_run_id": updated_run.id.clone(),
                                        "state": updated_run.state.as_str(),
                                    }),
                                ),
                            )
                            .await?;
                        } else {
                            let event = insert_event_log_row_tx(
                                tx,
                                JOB_UPDATED_TOPIC.to_string(),
                                Some(action_context.correlation_id),
                                serde_json::to_value(JobUpdated {
                                    job: definition_state.definition.clone(),
                                })?,
                            )
                            .await?;
                            insert_audit_log_row_tx(
                                tx,
                                &event,
                                &job_control_audit_row(
                                    &action_context,
                                    &actor,
                                    "cancel_job_run",
                                    &definition_state.definition.id,
                                    Some(updated_run.id.as_str()),
                                    json!({
                                        "job_id": definition_state.definition.id.clone(),
                                        "job_run_id": updated_run.id.clone(),
                                        "state": updated_run.state.as_str(),
                                    }),
                                ),
                            )
                            .await?;
                            events.push(event);
                        }

                        Ok((updated_run, events))
                    })
                })?;
        self.publish_events(events)?;
        Ok(updated_run)
    }

    pub fn perform_startup_recovery(&self) -> Result<()> {
        let events =
            self.inner
                .store
                .run_in_transaction("perform_startup_recovery", move |tx| {
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let recoverable = load_recoverable_runs_tx(tx).await?;
                        let mut events = Vec::new();
                        for (definition_state, run) in recoverable {
                            let (_, mut run_events) = update_run_terminal_tx(
                                tx,
                                &definition_state.definition,
                                &run,
                                JobExecutionOutcome::failed(
                                    "host_restarted",
                                    "host restarted while job was in flight",
                                    Some(json!({
                                        "message": "host restarted while job was in flight",
                                    })),
                                ),
                                now_ms,
                                true,
                            )
                            .await?;
                            events.append(&mut run_events);
                        }
                        Ok(events)
                    })
                })?;
        self.publish_events(events)
    }

    pub fn scheduler_tick(&self) -> Result<()> {
        let now_ms = TimestampMs::now().0;
        let due_job_ids = self.inner.store.list_due_job_ids(now_ms, 50)?;
        for job_id in due_job_ids {
            let _ = self.enqueue_scheduled_run(&job_id, now_ms)?;
        }
        Ok(())
    }

    pub fn dispatcher_tick(&self, shutdown: tokio::sync::watch::Receiver<bool>) -> Result<()> {
        for lane in JobLane::ALL {
            let running = self.inner.store.count_running_runs(lane)?;
            let available = self.inner.max_concurrent_runs.saturating_sub(running);
            for _ in 0..available {
                let Some(run) = self.claim_next_queued_run(lane)? else {
                    break;
                };
                let service = self.clone();
                let shutdown = shutdown.clone();
                tokio::spawn(async move {
                    if *shutdown.borrow() {
                        return;
                    }
                    service.execute_claimed_run(run).await;
                });
            }
        }
        Ok(())
    }

    async fn execute_claimed_run(&self, run: JobRun) {
        // Jobs read files, the network and other programs, so they get a thread of their own.
        // A job that panics is recorded as failed instead of staying "running" for good.
        let service = self.clone();
        let claimed = run.clone();
        let result = tokio::task::spawn_blocking(move || service.execute_run(claimed))
            .await
            .unwrap_or_else(|error| Err(anyhow!("the job stopped unexpectedly: {error}")));
        if let Err(error) = result {
            warn!(
                job_id = %run.job_id,
                job_run_id = %run.id,
                "job execution failed before terminal state was persisted: {error}"
            );
            for attempt in 1..=EXECUTION_RECOVERY_RETRY_ATTEMPTS {
                match self.fail_active_run_after_execution_error(&run, &error) {
                    Ok(true) => return,
                    Ok(false) => return,
                    Err(recovery_error) => {
                        if attempt == EXECUTION_RECOVERY_RETRY_ATTEMPTS {
                            warn!(
                                job_id = %run.job_id,
                                job_run_id = %run.id,
                                "failed to persist terminal failure after execution error: {recovery_error}"
                            );
                            return;
                        }
                        tokio::time::sleep(EXECUTION_RECOVERY_RETRY_DELAY).await;
                    }
                }
            }
        }
    }

    fn execute_run(&self, run: JobRun) -> Result<()> {
        let definition = self
            .inner
            .store
            .get_definition(&run.job_id)?
            .ok_or_else(|| anyhow!("job definition {} not found", run.job_id))?;
        let registry = read_lock(&self.inner.registry);
        let executor = registry
            .get(&run.job_id)
            .map(|registered| Arc::clone(&registered.executor));
        drop(registry);

        let outcome = match executor {
            Some(executor) => {
                let context = JobRunContext {
                    service: self.clone(),
                    job_id: definition.id.clone(),
                    job_run_id: run.id.clone(),
                    trigger_kind: run.trigger_kind,
                    requester: run.requester.clone(),
                    input_json: run.input_json.clone(),
                    timeout_at_ms: run.timeout_at_ms,
                };

                if context.deadline_exceeded() {
                    JobExecutionOutcome::failed(
                        "timeout",
                        "job exceeded its deadline before execution began",
                        Some(json!({ "message": "job timed out before execution began" })),
                    )
                } else {
                    match executor.execute(&context) {
                        Ok(outcome) => outcome,
                        Err(error) => JobExecutionOutcome::failed(
                            "executor_failed",
                            error.to_string(),
                            Some(json!({ "message": error.to_string() })),
                        ),
                    }
                }
            }
            None => JobExecutionOutcome::failed(
                "executor_missing",
                format!("no executor registered for job {}", run.job_id),
                Some(json!({
                    "message": format!("no executor registered for job {}", run.job_id),
                })),
            ),
        };

        self.finish_run(&run.id, outcome, false)?;
        Ok(())
    }

    fn fail_active_run_after_execution_error(
        &self,
        run: &JobRun,
        error: &anyhow::Error,
    ) -> Result<bool> {
        let run_id = run.id.clone();
        let error_message = error.to_string();
        let (recovered, events) = self.inner.store.run_in_transaction(
            "fail_active_run_after_execution_error",
            move |tx| {
                let run_id = run_id.clone();
                let error_message = error_message.clone();
                Box::pin(async move {
                    let Some((definition_state, current_run)) =
                        load_run_with_definition_tx(tx, &run_id).await?
                    else {
                        return Ok((false, Vec::new()));
                    };
                    if !matches!(
                        current_run.state,
                        JobRunState::Running | JobRunState::CancelRequested
                    ) {
                        return Ok((false, Vec::new()));
                    }

                    let (_, events) = update_run_terminal_tx(
                        tx,
                        &definition_state.definition,
                        &current_run,
                        JobExecutionOutcome::failed(
                            EXECUTION_INFRASTRUCTURE_FAILURE_CODE,
                            error_message.clone(),
                            Some(json!({
                                "message": error_message,
                            })),
                        ),
                        TimestampMs::now().0,
                        false,
                    )
                    .await?;
                    Ok((true, events))
                })
            },
        )?;
        self.publish_events(events)?;
        Ok(recovered)
    }

    pub fn record_progress(
        &self,
        run_id: &str,
        percent: Option<f64>,
        message: Option<String>,
        detail_json: Option<Value>,
    ) -> Result<()> {
        let run_id = run_id.to_string();
        let events = self
            .inner
            .store
            .run_in_transaction("record_progress", move |tx| {
                let run_id = run_id.clone();
                let message = message.clone();
                let detail_json = detail_json.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    let Some((definition_state, _run)) =
                        load_run_with_definition_tx(tx, &run_id).await?
                    else {
                        bail!("job run not found");
                    };
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE job_runs
                        SET progress_percent = {},
                            progress_message = {},
                            progress_detail_json = {},
                            heartbeat_at_ms = {}
                      WHERE job_run_id = {}
                        AND state IN ('running', 'cancel_requested')",
                        &[
                            SqlArg::OptF64(percent),
                            SqlArg::OptText(message),
                            SqlArg::OptText(
                                detail_json
                                    .as_ref()
                                    .map(|value| ensure_object(value.clone()).to_string()),
                            ),
                            i64_arg(now_ms, "now_ms")?,
                            SqlArg::Text(run_id.clone()),
                        ],
                    )
                    .await?;
                    let run = load_run_tx(tx, &run_id)
                        .await?
                        .ok_or_else(|| anyhow!("job run not found after progress update"))?;
                    let event = insert_event_log_row_tx(
                        tx,
                        JOB_RUN_PROGRESS_TOPIC.to_string(),
                        None,
                        serde_json::to_value(JobRunProgressed {
                            job: definition_state.definition.clone(),
                            run: run.clone(),
                        })?,
                    )
                    .await?;
                    Ok(vec![event])
                })
            })?;
        self.publish_events(events)?;
        Ok(())
    }

    pub fn record_heartbeat(&self, run_id: &str) -> Result<()> {
        let run_id = run_id.to_string();
        self.inner
            .store
            .run_in_transaction("record_heartbeat", move |tx| {
                let run_id = run_id.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE job_runs
                            SET heartbeat_at_ms = {}
                          WHERE job_run_id = {}",
                        &[
                            i64_arg(TimestampMs::now().0, "heartbeat_at_ms")?,
                            SqlArg::Text(run_id),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
    }

    pub fn is_cancel_requested(&self, run_id: &str) -> Result<bool> {
        let run_id = run_id.to_string();
        self.inner
            .store
            .run_in_transaction("is_cancel_requested", move |tx| {
                let run_id = run_id.clone();
                Box::pin(async move {
                    Ok(SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT state = 'cancel_requested' AS cancel_requested
                           FROM job_runs
                          WHERE job_run_id = {}",
                        &[SqlArg::Text(run_id)],
                    )
                    .await?
                    .map(|row| row.bool("cancel_requested"))
                    .transpose()?
                    .unwrap_or_default())
                })
            })
    }

    pub fn max_concurrent_runs(&self) -> u32 {
        self.inner.max_concurrent_runs
    }

    pub fn register_job(
        &self,
        registered: RegisteredJob,
        seed_from_topic: Option<&str>,
    ) -> Result<()> {
        let registration = registered.registration.clone();
        write_lock(&self.inner.registry).insert(registered);
        self.upsert_registration(&registration, seed_from_topic)
    }

    fn register_builtin_jobs(&self) -> Result<()> {
        let (registered, seed_topic) = event_log_prune_registered_job(
            self.inner.retention.clone(),
            self.inner.audit.clone(),
            Arc::clone(&self.inner.event_bus),
        );
        self.register_job(registered, Some(seed_topic))
    }

    fn upsert_registration(
        &self,
        registration: &JobRegistration,
        seed_from_topic: Option<&str>,
    ) -> Result<()> {
        let seed_last_run_finished_at_ms = if self
            .inner
            .store
            .get_definition(registration.id.as_str())?
            .is_none()
            && let Some(seed_from_topic) = seed_from_topic
        {
            self.inner
                .store
                .latest_event_occurrence(seed_from_topic)?
        } else {
            None
        };

        let registration = registration.clone();
        self.inner
            .store
            .run_in_transaction("upsert_job_registration", move |tx| {
                let registration = registration.clone();
                Box::pin(async move {
                    let now_ms = TimestampMs::now().0;
                    let _updated = if let Some(existing_state) =
                        load_definition_state_tx(tx, &registration.id).await?
                    {
                        upsert_existing_registration_tx(tx, &registration, &existing_state, now_ms)
                            .await?
                    } else {
                        insert_registration_tx(
                            tx,
                            &registration,
                            seed_last_run_finished_at_ms,
                            now_ms,
                        )
                        .await?
                    };
                    Ok(())
                })
            })
    }

    fn set_job_enabled(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
        enabled: bool,
    ) -> Result<JobDefinition> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let job_id = job_id.to_string();
        let (updated, events) =
            self.inner
                .store
                .run_in_transaction("set_job_enabled", move |tx| {
                    let action_context = action_context.clone();
                    let actor = actor.clone();
                    let job_id = job_id.clone();
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let Some(definition_state) = load_definition_state_tx(tx, &job_id).await?
                        else {
                            bail!("job not found");
                        };
                        update_definition_schedule_state_tx(
                            tx,
                            &definition_state,
                            definition_state.definition.deferred_until_ms,
                            enabled,
                            now_ms,
                        )
                        .await?;
                        let updated = load_definition_tx(tx, &job_id)
                            .await?
                            .ok_or_else(|| anyhow!("job not found after enablement change"))?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_UPDATED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(JobUpdated {
                                job: updated.clone(),
                            })?,
                        )
                        .await?;
                        insert_audit_log_row_tx(
                            tx,
                            &event,
                            &job_control_audit_row(
                                &action_context,
                                &actor,
                                if enabled { "enable_job" } else { "disable_job" },
                                &updated.id,
                                None,
                                json!({
                                    "job_id": updated.id.clone(),
                                    "enabled": updated.enabled,
                                }),
                            ),
                        )
                        .await?;
                        Ok((updated, vec![event]))
                    })
                })?;
        self.publish_events(events)?;
        Ok(updated)
    }

    fn set_job_deferral(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
        deferred_until_ms: Option<u64>,
    ) -> Result<JobDefinition> {
        let action_context = action_context.clone();
        let actor = actor.clone();
        let job_id = job_id.to_string();
        let (updated, events) =
            self.inner
                .store
                .run_in_transaction("set_job_deferral", move |tx| {
                    let action_context = action_context.clone();
                    let actor = actor.clone();
                    let job_id = job_id.clone();
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let Some(definition_state) = load_definition_state_tx(tx, &job_id).await?
                        else {
                            bail!("job not found");
                        };
                        update_definition_schedule_state_tx(
                            tx,
                            &definition_state,
                            deferred_until_ms,
                            definition_state.definition.enabled,
                            now_ms,
                        )
                        .await?;
                        let updated = load_definition_tx(tx, &job_id)
                            .await?
                            .ok_or_else(|| anyhow!("job not found after deferral change"))?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_UPDATED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(JobUpdated {
                                job: updated.clone(),
                            })?,
                        )
                        .await?;
                        insert_audit_log_row_tx(
                            tx,
                            &event,
                            &job_control_audit_row(
                                &action_context,
                                &actor,
                                "clear_job_deferral",
                                &updated.id,
                                None,
                                json!({
                                    "job_id": updated.id.clone(),
                                    "deferred_until_ms": updated.deferred_until_ms,
                                }),
                            ),
                        )
                        .await?;
                        Ok((updated, vec![event]))
                    })
                })?;
        self.publish_events(events)?;
        Ok(updated)
    }

    fn enqueue_scheduled_run(&self, job_id: &str, now_ms: u64) -> Result<Option<JobRun>> {
        let job_id = job_id.to_string();
        let (run, events) =
            self.inner
                .store
                .run_in_transaction("enqueue_scheduled_run", move |tx| {
                    let job_id = job_id.clone();
                    Box::pin(async move {
                        let Some(definition_state) = load_definition_state_tx(tx, &job_id).await?
                        else {
                            return Ok((None, Vec::new()));
                        };
                        if definition_state
                            .definition
                            .next_run_at_ms
                            .is_none_or(|due_at_ms| due_at_ms > now_ms)
                        {
                            return Ok((None, Vec::new()));
                        }

                        if let Some(active_run) = load_active_run_tx(tx, &job_id).await? {
                            if definition_state.pending_trigger.is_none() {
                                persist_pending_trigger_tx(
                                    tx,
                                    &job_id,
                                    Some(PendingTrigger {
                                        trigger_kind: JobTriggerKind::Schedule,
                                        requester: Some(requester_from_system()),
                                        input_json: None,
                                    }),
                                    now_ms,
                                )
                                .await?;
                            }
                            return Ok((Some(active_run), Vec::new()));
                        }

                        let run = insert_run_tx(
                            tx,
                            &definition_state.definition,
                            JobTriggerKind::Schedule,
                            Some(requester_from_system()),
                            None,
                            now_ms,
                        )
                        .await?;
                        update_definition_active_state_tx(tx, &definition_state.definition, now_ms)
                            .await?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_RUN_QUEUED_TOPIC.to_string(),
                            None,
                            serde_json::to_value(JobRunQueued {
                                job: definition_state.definition.clone(),
                                run: run.clone(),
                            })?,
                        )
                        .await?;
                        Ok((Some(run), vec![event]))
                    })
                })?;
        self.publish_events(events)?;
        Ok(run)
    }

    fn claim_next_queued_run(&self, lane: JobLane) -> Result<Option<JobRun>> {
        let (run, events) =
            self.inner
                .store
                .run_in_transaction("claim_next_queued_run", move |tx| {
                    Box::pin(async move {
                        let Some((definition_state, run_id)) =
                            select_next_queued_run_tx(tx, lane).await?
                        else {
                            return Ok((None, Vec::new()));
                        };
                        let now_ms = TimestampMs::now().0;
                        let timeout_at_ms =
                            definition_state
                                .definition
                                .timeout_secs
                                .map(|timeout_secs: u64| {
                                    now_ms.saturating_add(timeout_secs.saturating_mul(1000))
                                });
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "UPDATE job_runs
                                SET state = 'running',
                                    started_at_ms = {},
                                    heartbeat_at_ms = {},
                                    timeout_at_ms = {}
                              WHERE job_run_id = {}",
                            &[
                                i64_arg(now_ms, "started_at_ms")?,
                                i64_arg(now_ms, "heartbeat_at_ms")?,
                                opt_i64_arg(timeout_at_ms, "timeout_at_ms")?,
                                SqlArg::Text(run_id.clone()),
                            ],
                        )
                        .await?;
                        let run = load_run_tx(tx, &run_id)
                            .await?
                            .ok_or_else(|| anyhow!("queued run disappeared"))?;
                        let event = insert_event_log_row_tx(
                            tx,
                            JOB_RUN_STARTED_TOPIC.to_string(),
                            None,
                            serde_json::to_value(JobRunStarted {
                                job: definition_state.definition,
                                run: run.clone(),
                            })?,
                        )
                        .await?;
                        Ok((Some(run), vec![event]))
                    })
                })?;
        self.publish_events(events)?;
        Ok(run)
    }

    fn finish_run(
        &self,
        run_id: &str,
        outcome: JobExecutionOutcome,
        skip_follow_up: bool,
    ) -> Result<JobRun> {
        let run_id = run_id.to_string();
        let (updated_run, events) =
            self.inner
                .store
                .run_in_transaction("finish_run", move |tx| {
                    let run_id = run_id.clone();
                    let outcome = outcome.clone();
                    Box::pin(async move {
                        let now_ms = TimestampMs::now().0;
                        let Some((definition_state, run)) =
                            load_run_with_definition_tx(tx, &run_id).await?
                        else {
                            bail!("job run not found");
                        };
                        update_run_terminal_tx(
                            tx,
                            &definition_state.definition,
                            &run,
                            outcome,
                            now_ms,
                            skip_follow_up,
                        )
                        .await
                    })
                })?;
        self.publish_events(events)?;
        Ok(updated_run)
    }

    fn publish_events(&self, events: Vec<EventEnvelope>) -> Result<()> {
        for event in events {
            self.inner.event_bus.publish_committed(event)?;
        }
        Ok(())
    }
}

fn actor_requester(actor: &ActorContext) -> volt_model::jobs::JobRequester {
    volt_model::jobs::JobRequester {
        user_id: actor.user_id(),
        session_id: actor.session_id(),
        device_id: actor.device_id(),
        role: actor.role,
        is_system: actor.is_system,
    }
}

fn job_control_audit_row(
    action_context: &ActionContext,
    actor: &ActorContext,
    action: &str,
    job_id: &str,
    run_id: Option<&str>,
    summary_json: Value,
) -> AuditInsertRow {
    AuditInsertRow {
        category: AuditCategory::Operations,
        action: action.to_string(),
        outcome: AuditOutcome::Succeeded,
        origin: action_context.origin,
        actor: AuditActorRef::from_actor(actor),
        resource: Some(AuditResourceRef {
            kind: "job".to_string(),
            id: job_id.to_string(),
        }),
        target: run_id.map(|run_id| AuditTargetRef {
            kind: "job_run".to_string(),
            id: run_id.to_string(),
        }),
        summary_json: ensure_object(summary_json),
    }
}

async fn load_definition_tx(
    transaction: &mut SqlTx<'_>,
    job_id: &str,
) -> Result<Option<JobDefinition>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "SELECT * FROM job_definitions WHERE job_id = {}",
        &[SqlArg::Text(job_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_definition_row)
    .transpose()
}

async fn load_definition_state_tx(
    transaction: &mut SqlTx<'_>,
    job_id: &str,
) -> Result<Option<StoredJobDefinition>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "SELECT * FROM job_definitions WHERE job_id = {}",
        &[SqlArg::Text(job_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_definition_state_row)
    .transpose()
}

async fn load_run_tx(transaction: &mut SqlTx<'_>, run_id: &str) -> Result<Option<JobRun>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "SELECT * FROM job_runs WHERE job_run_id = {}",
        &[SqlArg::Text(run_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_run_row)
    .transpose()
}

async fn load_run_with_definition_tx(
    transaction: &mut SqlTx<'_>,
    run_id: &str,
) -> Result<Option<(StoredJobDefinition, JobRun)>> {
    let Some(run) = load_run_tx(transaction, run_id).await? else {
        return Ok(None);
    };
    let Some(definition_state) = load_definition_state_tx(transaction, &run.job_id).await? else {
        return Ok(None);
    };
    Ok(Some((definition_state, run)))
}

async fn load_active_run_tx(transaction: &mut SqlTx<'_>, job_id: &str) -> Result<Option<JobRun>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "SELECT *
           FROM job_runs
          WHERE job_id = {}
            AND state IN ('queued', 'running', 'cancel_requested')
          ORDER BY
            CASE state
                WHEN 'running' THEN 0
                WHEN 'cancel_requested' THEN 1
                ELSE 2
            END,
            queued_at_ms DESC
          LIMIT 1",
        &[SqlArg::Text(job_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_run_row)
    .transpose()
}

async fn load_recoverable_runs_tx(
    transaction: &mut SqlTx<'_>,
) -> Result<Vec<(StoredJobDefinition, JobRun)>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "SELECT job_run_id
           FROM job_runs
          WHERE state IN ('running', 'cancel_requested')
          ORDER BY queued_at_ms ASC",
        &[],
    )
    .await?;
    let run_ids = rows
        .iter()
        .map(|row| row.text("job_run_id"))
        .collect::<Result<Vec<_>>>()?;
    let mut recovered = Vec::new();
    for run_id in run_ids {
        if let Some(pair) = load_run_with_definition_tx(transaction, &run_id).await? {
            recovered.push(pair);
        }
    }
    Ok(recovered)
}

/// The next run of a lane: what a person asked for first, then the longest waiting.
async fn select_next_queued_run_tx(
    transaction: &mut SqlTx<'_>,
    lane: JobLane,
) -> Result<Option<(StoredJobDefinition, String)>> {
    let queued = SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        &format!(
            "SELECT job_id, job_run_id
               FROM job_runs
              WHERE state = 'queued'
                AND {}
              ORDER BY
                CASE WHEN requester_is_system = {{}} THEN 0 ELSE 1 END,
                queued_at_ms ASC,
                job_run_id ASC
              LIMIT 1",
            lane.condition()
        ),
        &[SqlArg::Bool(false)],
    )
    .await?
    .map(|row| Ok::<_, anyhow::Error>((row.text("job_id")?, row.text("job_run_id")?)))
    .transpose()?;
    let Some((job_id, run_id)) = queued else {
        return Ok(None);
    };
    let definition_state = load_definition_state_tx(transaction, &job_id)
        .await?
        .ok_or_else(|| anyhow!("job definition {job_id} missing"))?;
    Ok(Some((definition_state, run_id)))
}

async fn insert_registration_tx(
    transaction: &mut SqlTx<'_>,
    registration: &JobRegistration,
    seed_last_run_finished_at_ms: Option<u64>,
    now_ms: u64,
) -> Result<JobDefinition> {
    let schedule_json = serde_json::to_string(&registration.schedule)?;
    let last_run_finished_at_ms = seed_last_run_finished_at_ms;
    let next_run_at_ms = next_run_at_ms(
        &registration.schedule,
        registration.enabled,
        JobRegistrationState::Registered,
        None,
        last_run_finished_at_ms,
        false,
        now_ms,
    )?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "INSERT INTO job_definitions (
            job_id,
            display_name,
            description,
            owner_kind,
            owner_id,
            family_key,
            schedule_json,
            enabled,
            deferred_until_ms,
            next_run_at_ms,
            last_run_id,
            last_run_state,
            last_run_started_at_ms,
            last_run_finished_at_ms,
            last_run_error_code,
            timeout_secs,
            supports_cancellation,
            concurrency_policy,
            registration_state,
            coalesced_trigger_kind,
            coalesced_requester_user_id,
            coalesced_requester_session_id,
            coalesced_requester_device_id,
            coalesced_requester_role,
            coalesced_requester_is_system,
            coalesced_input_json,
            created_at_ms,
            updated_at_ms
        )
        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, NULL, {}, NULL, NULL, NULL, {}, NULL, {}, {}, {}, 'registered', NULL, NULL, NULL, NULL, NULL, NULL, NULL, {}, {})",
        &[
            SqlArg::Text(registration.id.clone()),
            SqlArg::Text(registration.display_name.clone()),
            SqlArg::OptText(registration.description.clone()),
            SqlArg::Text(registration.owner.kind.as_str().to_string()),
            SqlArg::Text(registration.owner.owner_id.clone()),
            SqlArg::Text(registration.owner.family_key.clone()),
            SqlArg::Text(schedule_json),
            bool_arg(registration.enabled),
            opt_i64_arg(next_run_at_ms, "next_run_at_ms")?,
            opt_i64_arg(last_run_finished_at_ms, "last_run_finished_at_ms")?,
            opt_i64_arg(registration.timeout_secs, "timeout_secs")?,
            bool_arg(registration.supports_cancellation),
            SqlArg::Text(registration.concurrency_policy.as_str().to_string()),
            i64_arg(now_ms, "now_ms")?,
            i64_arg(now_ms, "now_ms")?,
        ],
    )
    .await?;
    load_definition_tx(transaction, &registration.id)
        .await?
        .ok_or_else(|| anyhow!("failed to load inserted job definition"))
}

async fn upsert_existing_registration_tx(
    transaction: &mut SqlTx<'_>,
    registration: &JobRegistration,
    existing_state: &StoredJobDefinition,
    now_ms: u64,
) -> Result<JobDefinition> {
    let schedule = if existing_state.schedule_customized {
        &existing_state.definition.schedule
    } else {
        &registration.schedule
    };
    let schedule_json = schedule_json(schedule, existing_state.schedule_customized)?;
    let next_run_at = next_run_at_ms(
        schedule,
        existing_state.definition.enabled,
        JobRegistrationState::Registered,
        existing_state.definition.deferred_until_ms,
        existing_state.definition.last_run_finished_at_ms,
        load_active_run_tx(transaction, &existing_state.definition.id)
            .await?
            .is_some(),
        now_ms,
    )?;
    // A daily or weekly run that came due while the server was off still runs once.
    let next_run_at = match (next_run_at, existing_state.definition.next_run_at_ms) {
        (Some(_), Some(missed))
            if missed <= now_ms
                && existing_state.definition.schedule == *schedule
                && matches!(
                    schedule,
                    JobSchedule::Daily { .. } | JobSchedule::Weekly { .. }
                ) =>
        {
            Some(missed)
        }
        (next, _) => next,
    };
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_definitions
            SET display_name = {},
                description = {},
                owner_kind = {},
                owner_id = {},
                family_key = {},
                schedule_json = {},
                registration_state = 'registered',
                timeout_secs = {},
                supports_cancellation = {},
                concurrency_policy = {},
                next_run_at_ms = {},
                updated_at_ms = {}
          WHERE job_id = {}",
        &[
            SqlArg::Text(registration.display_name.clone()),
            SqlArg::OptText(registration.description.clone()),
            SqlArg::Text(registration.owner.kind.as_str().to_string()),
            SqlArg::Text(registration.owner.owner_id.clone()),
            SqlArg::Text(registration.owner.family_key.clone()),
            SqlArg::Text(schedule_json),
            opt_i64_arg(registration.timeout_secs, "timeout_secs")?,
            bool_arg(registration.supports_cancellation),
            SqlArg::Text(registration.concurrency_policy.as_str().to_string()),
            opt_i64_arg(next_run_at, "next_run_at_ms")?,
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(registration.id.clone()),
        ],
    )
    .await?;
    load_definition_tx(transaction, &registration.id)
        .await?
        .ok_or_else(|| anyhow!("failed to load updated job definition"))
}

async fn persist_pending_trigger_tx(
    transaction: &mut SqlTx<'_>,
    job_id: &str,
    pending_trigger: Option<PendingTrigger>,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_definitions
            SET coalesced_trigger_kind = {},
                coalesced_requester_user_id = {},
                coalesced_requester_session_id = {},
                coalesced_requester_device_id = {},
                coalesced_requester_role = {},
                coalesced_requester_is_system = {},
                coalesced_input_json = {},
                updated_at_ms = {}
          WHERE job_id = {}",
        &[
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .map(|trigger| trigger.trigger_kind.as_str().to_string()),
            ),
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.requester.as_ref())
                    .and_then(|requester| requester.user_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.requester.as_ref())
                    .and_then(|requester| requester.session_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.requester.as_ref())
                    .and_then(|requester| requester.device_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.requester.as_ref())
                    .map(|requester| requester.role.as_str().to_string()),
            ),
            SqlArg::OptBool(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.requester.as_ref())
                    .map(|requester| requester.is_system),
            ),
            SqlArg::OptText(
                pending_trigger
                    .as_ref()
                    .and_then(|trigger| trigger.input_json.as_ref())
                    .map(|value| value.to_string()),
            ),
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(job_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_definition_active_state_tx(
    transaction: &mut SqlTx<'_>,
    definition: &JobDefinition,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_definitions
            SET next_run_at_ms = NULL,
                updated_at_ms = {}
          WHERE job_id = {}",
        &[
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(definition.id.clone()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_definition_schedule_state_tx(
    transaction: &mut SqlTx<'_>,
    definition_state: &StoredJobDefinition,
    deferred_until_ms: Option<u64>,
    enabled: bool,
    now_ms: u64,
) -> Result<()> {
    update_definition_schedule_tx(
        transaction,
        definition_state,
        &definition_state.definition.schedule,
        definition_state.schedule_customized,
        deferred_until_ms,
        enabled,
        now_ms,
    )
    .await
}

async fn update_definition_schedule_tx(
    transaction: &mut SqlTx<'_>,
    definition_state: &StoredJobDefinition,
    schedule: &JobSchedule,
    customized: bool,
    deferred_until_ms: Option<u64>,
    enabled: bool,
    now_ms: u64,
) -> Result<()> {
    let has_active_run = load_active_run_tx(transaction, &definition_state.definition.id)
        .await?
        .is_some();
    let next_run = next_run_at_ms(
        schedule,
        enabled,
        definition_state.definition.registration_state,
        deferred_until_ms,
        definition_state.definition.last_run_finished_at_ms,
        has_active_run,
        now_ms,
    )?;
    let schedule_json = schedule_json(schedule, customized)?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_definitions
            SET schedule_json = {},
                enabled = {},
                deferred_until_ms = {},
                next_run_at_ms = {},
                updated_at_ms = {}
          WHERE job_id = {}",
        &[
            SqlArg::Text(schedule_json),
            bool_arg(enabled),
            opt_i64_arg(deferred_until_ms, "deferred_until_ms")?,
            opt_i64_arg(next_run, "next_run_at_ms")?,
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(definition_state.definition.id.clone()),
        ],
    )
    .await?;
    Ok(())
}

async fn insert_run_tx(
    transaction: &mut SqlTx<'_>,
    definition: &JobDefinition,
    trigger_kind: JobTriggerKind,
    requester: Option<volt_model::jobs::JobRequester>,
    input_json: Option<Value>,
    now_ms: u64,
) -> Result<JobRun> {
    let run_id = uuid::Uuid::now_v7().to_string();
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "INSERT INTO job_runs (
            job_run_id,
            job_id,
            trigger_kind,
            requester_user_id,
            requester_session_id,
            requester_device_id,
            requester_role,
            requester_is_system,
            state,
            queued_at_ms,
            started_at_ms,
            finished_at_ms,
            progress_percent,
            progress_message,
            progress_detail_json,
            heartbeat_at_ms,
            supports_cancellation,
            timeout_at_ms,
            input_json,
            result_summary_json,
            error_code,
            error_message
        )
        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, 'queued', {}, NULL, NULL, NULL, NULL, NULL, NULL, {}, NULL, {}, NULL, NULL, NULL)",
        &[
            SqlArg::Text(run_id.clone()),
            SqlArg::Text(definition.id.clone()),
            SqlArg::Text(trigger_kind.as_str().to_string()),
            SqlArg::OptText(
                requester
                    .as_ref()
                    .and_then(|requester| requester.user_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                requester
                    .as_ref()
                    .and_then(|requester| requester.session_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                requester
                    .as_ref()
                    .and_then(|requester| requester.device_id)
                    .map(|id| id.to_string()),
            ),
            SqlArg::OptText(
                requester
                    .as_ref()
                    .map(|requester| requester.role.as_str().to_string()),
            ),
            SqlArg::Bool(
                requester
                    .as_ref()
                    .map(|requester| requester.is_system)
                    .unwrap_or_default(),
            ),
            i64_arg(now_ms, "now_ms")?,
            bool_arg(definition.supports_cancellation),
            SqlArg::OptText(input_json.map(|value| value.to_string())),
        ],
    )
    .await?;
    load_run_tx(transaction, &run_id)
        .await?
        .ok_or_else(|| anyhow!("failed to load inserted job run"))
}

async fn update_run_terminal_tx(
    transaction: &mut SqlTx<'_>,
    definition: &JobDefinition,
    run: &JobRun,
    outcome: JobExecutionOutcome,
    now_ms: u64,
    skip_follow_up: bool,
) -> Result<(JobRun, Vec<EventEnvelope>)> {
    let (state, result_summary_json, error_code, error_message) = match outcome {
        JobExecutionOutcome::Succeeded {
            result_summary_json,
        } => (
            JobRunState::Succeeded,
            Some(ensure_object(result_summary_json)),
            None,
            None,
        ),
        JobExecutionOutcome::Failed {
            error_code,
            error_message,
            result_summary_json,
        } => (
            JobRunState::Failed,
            result_summary_json.map(ensure_object),
            Some(error_code),
            Some(error_message),
        ),
        JobExecutionOutcome::Cancelled {
            result_summary_json,
        } => (
            JobRunState::Cancelled,
            result_summary_json.map(ensure_object),
            None,
            None,
        ),
    };
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_runs
            SET state = {},
                finished_at_ms = {},
                result_summary_json = {},
                error_code = {},
                error_message = {},
                heartbeat_at_ms = {}
          WHERE job_run_id = {}",
        &[
            SqlArg::Text(state.as_str().to_string()),
            i64_arg(now_ms, "now_ms")?,
            SqlArg::OptText(result_summary_json.as_ref().map(|value| value.to_string())),
            SqlArg::OptText(error_code),
            SqlArg::OptText(error_message),
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(run.id.clone()),
        ],
    )
    .await?;
    let updated_run = load_run_tx(transaction, &run.id)
        .await?
        .ok_or_else(|| anyhow!("failed to load finalized job run"))?;
    let pending = load_definition_state_tx(transaction, &definition.id)
        .await?
        .ok_or_else(|| anyhow!("job definition disappeared"))?
        .pending_trigger;
    let mut follow_up = None;
    if !skip_follow_up {
        if let Some(pending) = pending.clone() {
            let should_follow_up = match pending.trigger_kind {
                JobTriggerKind::Schedule => {
                    definition.enabled
                        && definition.registration_state == JobRegistrationState::Registered
                }
                _ => definition.registration_state == JobRegistrationState::Registered,
            };
            if should_follow_up {
                follow_up = Some(
                    insert_run_tx(
                        transaction,
                        definition,
                        pending.trigger_kind,
                        pending.requester.clone(),
                        pending.input_json.clone(),
                        now_ms,
                    )
                    .await?,
                );
            }
        }
    }

    let next_run = if follow_up.is_some() {
        None
    } else {
        next_run_at_ms(
            &definition.schedule,
            definition.enabled,
            definition.registration_state,
            definition.deferred_until_ms,
            Some(now_ms),
            false,
            now_ms,
        )?
    };
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "UPDATE job_definitions
            SET last_run_id = {},
                last_run_state = {},
                last_run_started_at_ms = {},
                last_run_finished_at_ms = {},
                last_run_error_code = {},
                next_run_at_ms = {},
                coalesced_trigger_kind = NULL,
                coalesced_requester_user_id = NULL,
                coalesced_requester_session_id = NULL,
                coalesced_requester_device_id = NULL,
                coalesced_requester_role = NULL,
                coalesced_requester_is_system = NULL,
                coalesced_input_json = NULL,
                updated_at_ms = {}
          WHERE job_id = {}",
        &[
            SqlArg::Text(updated_run.id.clone()),
            SqlArg::Text(updated_run.state.as_str().to_string()),
            opt_i64_arg(updated_run.started_at_ms, "last_run_started_at_ms")?,
            i64_arg(now_ms, "now_ms")?,
            SqlArg::OptText(updated_run.error_code.clone()),
            opt_i64_arg(next_run, "next_run_at_ms")?,
            i64_arg(now_ms, "now_ms")?,
            SqlArg::Text(definition.id.clone()),
        ],
    )
    .await?;
    let updated_definition = load_definition_tx(transaction, &definition.id)
        .await?
        .ok_or_else(|| anyhow!("job definition disappeared"))?;

    let terminal_payload = match updated_run.state {
        JobRunState::Succeeded => serde_json::to_value(JobRunCompleted {
            job: updated_definition.clone(),
            run: updated_run.clone(),
        })?,
        JobRunState::Failed => serde_json::to_value(JobRunFailed {
            job: updated_definition.clone(),
            run: updated_run.clone(),
        })?,
        JobRunState::Cancelled => serde_json::to_value(JobRunCancelled {
            job: updated_definition.clone(),
            run: updated_run.clone(),
        })?,
        _ => unreachable!(),
    };
    let terminal_event = insert_event_log_row_tx(
        transaction,
        match updated_run.state {
            JobRunState::Succeeded => JOB_RUN_COMPLETED_TOPIC,
            JobRunState::Failed => JOB_RUN_FAILED_TOPIC,
            JobRunState::Cancelled => JOB_RUN_CANCELLED_TOPIC,
            _ => unreachable!("terminal state required"),
        }
        .to_string(),
        None,
        terminal_payload,
    )
    .await?;

    let mut events = vec![terminal_event];
    if let Some(follow_up) = follow_up {
        events.push(
            insert_event_log_row_tx(
                transaction,
                JOB_RUN_QUEUED_TOPIC.to_string(),
                None,
                serde_json::to_value(JobRunQueued {
                    job: updated_definition,
                    run: follow_up,
                })?,
            )
            .await?,
        );
    }

    Ok((updated_run, events))
}

fn bool_arg(value: bool) -> SqlArg {
    SqlArg::Bool(value)
}

fn i64_arg(value: u64, field: &str) -> Result<SqlArg> {
    Ok(SqlArg::I64(i64_from_u64(value, field)?))
}

fn opt_i64_arg(value: Option<u64>, field: &str) -> Result<SqlArg> {
    Ok(SqlArg::OptI64(
        value.map(|value| i64_from_u64(value, field)).transpose()?,
    ))
}

fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
