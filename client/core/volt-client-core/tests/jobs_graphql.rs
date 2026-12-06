use volt_client_core::jobs::graphql::{
    JOB_EVENT_HISTORY_QUERY, JOB_EVENTS_SUBSCRIPTION, LOAD_JOB_RUN_QUERY, LOAD_JOB_RUNS_QUERY,
    LOAD_JOBS_QUERY, RUN_JOB_NOW_MUTATION,
};

#[test]
fn load_jobs_query_requests_definition_operational_state() {
    assert!(LOAD_JOBS_QUERY.contains("jobs"));
    assert!(LOAD_JOBS_QUERY.contains("nextRunAtMs"));
    assert!(LOAD_JOBS_QUERY.contains("registrationState"));
}

#[test]
fn load_job_runs_query_requests_progress_and_outcome_fields() {
    assert!(LOAD_JOB_RUNS_QUERY.contains("jobRuns"));
    assert!(LOAD_JOB_RUNS_QUERY.contains("progressPercent"));
    assert!(LOAD_JOB_RUNS_QUERY.contains("resultSummaryJson"));
}

#[test]
fn load_job_run_query_requests_single_run_projection() {
    assert!(LOAD_JOB_RUN_QUERY.contains("jobRun(id: $id)"));
    assert!(LOAD_JOB_RUN_QUERY.contains("progressPercent"));
    assert!(LOAD_JOB_RUN_QUERY.contains("resultSummaryJson"));
}

#[test]
fn run_job_now_mutation_returns_run_state_for_projection() {
    assert!(RUN_JOB_NOW_MUTATION.contains("runJobNow"));
    assert!(RUN_JOB_NOW_MUTATION.contains("disposition"));
    assert!(RUN_JOB_NOW_MUTATION.contains("queuedAtMs"));
}

#[test]
fn job_events_subscription_requests_reconnectable_event_shape() {
    assert!(JOB_EVENTS_SUBSCRIPTION.contains("jobEvents"));
    assert!(JOB_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(JOB_EVENTS_SUBSCRIPTION.contains("occurredAtMs"));
}

#[test]
fn job_event_history_query_requests_replayable_event_shape() {
    assert!(JOB_EVENT_HISTORY_QUERY.contains("jobEventHistory"));
    assert!(JOB_EVENT_HISTORY_QUERY.contains("sequence"));
    assert!(JOB_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
    assert!(JOB_EVENT_HISTORY_QUERY.contains("registrationState"));
}
