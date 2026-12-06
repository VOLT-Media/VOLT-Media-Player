use volt_client_core::jobs::projection::{
    JobConcurrencyPolicySnapshot, JobEventHistoryBatch, JobEventKindSnapshot, JobEventSnapshot,
    JobProjectionState, JobRegistrationStateSnapshot, JobRequesterRoleSnapshot,
    JobRequesterSnapshot, JobRunQuerySnapshot, JobRunSnapshot, JobRunStateSnapshot,
    JobRunsSnapshot, JobScheduleKindSnapshot, JobSummarySnapshot, JobTriggerKindSnapshot,
    JobsSnapshot, RunJobNowSnapshot,
};

fn job(id: &str, display_name: &str) -> JobSummarySnapshot {
    JobSummarySnapshot {
        id: id.to_string(),
        display_name: display_name.to_string(),
        registration_state: JobRegistrationStateSnapshot::Registered,
    }
}

fn run(
    id: &str,
    job_id: &str,
    state: JobRunStateSnapshot,
    progress_percent: Option<f64>,
) -> JobRunSnapshot {
    JobRunSnapshot {
        id: id.to_string(),
        job_id: job_id.to_string(),
        trigger_kind: JobTriggerKindSnapshot::Manual,
        requester: Some(JobRequesterSnapshot {
            user_id: Some("user-1".to_string()),
            session_id: Some("session-1".to_string()),
            device_id: Some("device-1".to_string()),
            role: JobRequesterRoleSnapshot::Admin,
            is_system: false,
        }),
        state,
        queued_at_ms: 1_000,
        started_at_ms: Some(1_100),
        finished_at_ms: None,
        progress_percent,
        progress_message: None,
        progress_detail_json: None,
        heartbeat_at_ms: Some(1_200),
        supports_cancellation: true,
        timeout_at_ms: Some(30_000),
        input_json: Some(serde_json::json!({ "force": true })),
        result_summary_json: None,
        error_code: None,
        error_message: None,
    }
}

fn event(
    sequence: u64,
    kind: JobEventKindSnapshot,
    job: JobSummarySnapshot,
    run: Option<JobRunSnapshot>,
) -> JobEventSnapshot {
    JobEventSnapshot {
        kind,
        sequence,
        occurred_at_ms: sequence * 100,
        job,
        run,
    }
}

fn job_definition_payload(id: &str, display_name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "displayName": display_name,
        "description": "Runs a library scan",
        "owner": {
            "kind": "FIRST_PARTY",
            "ownerId": "volt",
            "familyKey": "library"
        },
        "schedule": {
            "kind": "INTERVAL",
            "onceAtMs": null,
            "anchorAtMs": 1000,
            "intervalSecs": 3600,
            "weekday": null,
            "hour": null,
            "minute": null,
            "timezone": "UTC"
        },
        "enabled": true,
        "deferredUntilMs": null,
        "nextRunAtMs": 4600,
        "lastRunId": "run-1",
        "lastRunState": "SUCCEEDED",
        "lastRunStartedAtMs": 1100,
        "lastRunFinishedAtMs": 1500,
        "lastRunErrorCode": null,
        "timeoutSecs": 300,
        "supportsCancellation": true,
        "concurrencyPolicy": "SINGLETON",
        "registrationState": "REGISTERED"
    })
}

fn run_payload(id: &str, state: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "jobId": "library.scan",
        "triggerKind": "MANUAL",
        "requester": {
            "userId": "user-1",
            "sessionId": "session-1",
            "deviceId": "device-1",
            "role": "ADMIN",
            "isSystem": false
        },
        "state": state,
        "queuedAtMs": 1000,
        "startedAtMs": 1100,
        "finishedAtMs": null,
        "progressPercent": 55.0,
        "progressMessage": "halfway",
        "progressDetailJson": { "phase": "scan" },
        "heartbeatAtMs": 1200,
        "supportsCancellation": true,
        "timeoutAtMs": 30000,
        "inputJson": { "force": true },
        "resultSummaryJson": null,
        "errorCode": null,
        "errorMessage": null
    })
}

#[test]
fn jobs_snapshot_decodes_definition_connection() {
    let data = serde_json::json!({
        "jobs": {
            "totalCount": 1,
            "nodes": [job_definition_payload("library.scan", "Scan Library")]
        }
    });

    let snapshot = JobsSnapshot::from_graphql_data(&data).expect("jobs should decode");

    assert_eq!(snapshot.jobs.total_count, 1);
    assert_eq!(
        snapshot.jobs.nodes[0].schedule.kind,
        JobScheduleKindSnapshot::Interval
    );
    assert_eq!(
        snapshot.jobs.nodes[0].concurrency_policy,
        JobConcurrencyPolicySnapshot::Singleton
    );
}

#[test]
fn job_runs_snapshot_decodes_run_connection() {
    let data = serde_json::json!({
        "jobRuns": {
            "totalCount": 1,
            "nodes": [run_payload("run-1", "RUNNING")]
        }
    });

    let snapshot = JobRunsSnapshot::from_graphql_data(&data).expect("job runs should decode");

    assert_eq!(snapshot.job_runs.nodes[0].progress_percent, Some(55.0));
}

#[test]
fn job_run_query_snapshot_allows_missing_run() {
    let snapshot = JobRunQuerySnapshot::from_graphql_data(&serde_json::json!({
        "jobRun": null
    }))
    .expect("null job run should decode");

    assert_eq!(snapshot.job_run, None);
}

#[test]
fn run_job_now_snapshot_decodes_disposition_and_run() {
    let data = serde_json::json!({
        "runJobNow": {
            "disposition": "STARTED_NEW",
            "run": run_payload("run-2", "QUEUED")
        }
    });

    let snapshot = RunJobNowSnapshot::from_graphql_data(&data).expect("run now should decode");

    assert_eq!(snapshot.run_job_now.run.state, JobRunStateSnapshot::Queued);
}

#[test]
fn jobs_snapshot_rejects_missing_jobs_field() {
    let error =
        JobsSnapshot::from_graphql_data(&serde_json::json!({})).expect_err("missing jobs fails");

    assert_eq!(error.to_string(), "GraphQL response did not include jobs");
}

#[test]
fn job_projection_applies_job_and_run_events() {
    let mut projection = JobProjectionState::default();

    assert!(projection.apply_event(event(
        1,
        JobEventKindSnapshot::JobRunQueued,
        job("library.scan", "Scan Library"),
        Some(run(
            "run-1",
            "library.scan",
            JobRunStateSnapshot::Queued,
            Some(0.0)
        )),
    )));

    let projected_job = projection.job("library.scan").expect("projected job");
    let projected_run = projection.run("run-1").expect("projected run");
    assert_eq!(projected_job.job.display_name, "Scan Library");
    assert_eq!(projected_run.run.state, JobRunStateSnapshot::Queued);
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn job_projection_updates_run_progress_from_newer_events() {
    let mut projection = JobProjectionState::default();

    projection.apply_event(event(
        1,
        JobEventKindSnapshot::JobRunQueued,
        job("library.scan", "Scan Library"),
        Some(run(
            "run-1",
            "library.scan",
            JobRunStateSnapshot::Queued,
            Some(0.0),
        )),
    ));
    assert!(projection.apply_event(event(
        2,
        JobEventKindSnapshot::JobRunProgressed,
        job("library.scan", "Scan Library"),
        Some(run(
            "run-1",
            "library.scan",
            JobRunStateSnapshot::Running,
            Some(42.5),
        )),
    )));

    let projected_run = projection.run("run-1").expect("projected run");
    assert_eq!(projected_run.sequence, 2);
    assert_eq!(projected_run.run.state, JobRunStateSnapshot::Running);
    assert_eq!(projected_run.run.progress_percent, Some(42.5));
}

#[test]
fn job_projection_ignores_stale_events_for_existing_job_and_run() {
    let mut projection = JobProjectionState::default();

    assert!(projection.apply_event(event(
        5,
        JobEventKindSnapshot::JobRunProgressed,
        job("library.scan", "Scan Library"),
        Some(run(
            "run-1",
            "library.scan",
            JobRunStateSnapshot::Running,
            Some(80.0),
        )),
    )));
    assert!(!projection.apply_event(event(
        4,
        JobEventKindSnapshot::JobRunProgressed,
        job("library.scan", "Old Name"),
        Some(run(
            "run-1",
            "library.scan",
            JobRunStateSnapshot::Running,
            Some(25.0),
        )),
    )));

    let projected_job = projection.job("library.scan").expect("projected job");
    let projected_run = projection.run("run-1").expect("projected run");
    assert_eq!(projected_job.job.display_name, "Scan Library");
    assert_eq!(projected_run.run.progress_percent, Some(80.0));
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn job_projection_can_bootstrap_from_current_query_state() {
    let mut projection = JobProjectionState::default();

    projection.replace_job(job("library.scan", "Scan Library"));
    projection.replace_run(run(
        "run-1",
        "library.scan",
        JobRunStateSnapshot::Running,
        Some(10.0),
    ));

    assert_eq!(projection.job_len(), 1);
    assert_eq!(projection.run("run-1").expect("projected run").sequence, 0);
}

#[test]
fn job_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "jobEventHistory": [{
            "kind": "JOB_RUN_PROGRESSED",
            "sequence": 8,
            "occurredAtMs": 800,
            "job": {
                "id": "library.scan",
                "displayName": "Scan Library",
                "registrationState": "REGISTERED"
            },
            "run": {
                "id": "run-1",
                "jobId": "library.scan",
                "triggerKind": "MANUAL",
                "requester": {
                    "userId": "user-1",
                    "sessionId": "session-1",
                    "deviceId": "device-1",
                    "role": "ADMIN",
                    "isSystem": false
                },
                "state": "RUNNING",
                "queuedAtMs": 1000,
                "startedAtMs": 1100,
                "finishedAtMs": null,
                "progressPercent": 55.0,
                "progressMessage": "halfway",
                "progressDetailJson": { "phase": "scan" },
                "heartbeatAtMs": 1200,
                "supportsCancellation": true,
                "timeoutAtMs": 30000,
                "inputJson": { "force": true },
                "resultSummaryJson": null,
                "errorCode": null,
                "errorMessage": null
            }
        }]
    });

    let (_, events) = JobEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 8);
    assert_eq!(events[0].job.id, "library.scan");
    assert_eq!(
        events[0].run.as_ref().and_then(|run| run.progress_percent),
        Some(55.0)
    );
}

#[test]
fn job_event_history_batch_rejects_missing_field() {
    let error = JobEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL jobEventHistory response did not include jobEventHistory"
    );
}
