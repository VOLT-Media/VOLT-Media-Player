pub const LOAD_JOBS_QUERY: &str = r#"
query LoadJobs($filter: JobFilterInput, $page: ConnectionPageInput) {
  jobs(filter: $filter, page: $page) {
    totalCount
    nodes {
      id
      displayName
      description
      owner {
        kind
        ownerId
        familyKey
      }
      schedule {
        kind
        onceAtMs
        anchorAtMs
        intervalSecs
        weekday
        hour
        minute
        timezone
      }
      enabled
      deferredUntilMs
      nextRunAtMs
      lastRunId
      lastRunState
      lastRunStartedAtMs
      lastRunFinishedAtMs
      lastRunErrorCode
      timeoutSecs
      supportsCancellation
      concurrencyPolicy
      registrationState
    }
  }
}
"#;

pub const LOAD_JOB_RUNS_QUERY: &str = r#"
query LoadJobRuns($filter: JobRunFilterInput, $page: ConnectionPageInput) {
  jobRuns(filter: $filter, page: $page) {
    totalCount
    nodes {
      id
      jobId
      triggerKind
      requester {
        userId
        sessionId
        deviceId
        role
        isSystem
      }
      state
      queuedAtMs
      startedAtMs
      finishedAtMs
      progressPercent
      progressMessage
      progressDetailJson
      heartbeatAtMs
      supportsCancellation
      timeoutAtMs
      inputJson
      resultSummaryJson
      errorCode
      errorMessage
    }
  }
}
"#;

pub const LOAD_JOB_RUN_QUERY: &str = r#"
query LoadJobRun($id: String!) {
  jobRun(id: $id) {
    id
    jobId
    triggerKind
    requester {
      userId
      sessionId
      deviceId
      role
      isSystem
    }
    state
    queuedAtMs
    startedAtMs
    finishedAtMs
    progressPercent
    progressMessage
    progressDetailJson
    heartbeatAtMs
    supportsCancellation
    timeoutAtMs
    inputJson
    resultSummaryJson
    errorCode
    errorMessage
  }
}
"#;

pub const RUN_JOB_NOW_MUTATION: &str = r#"
mutation RunJobNow($id: String!) {
  runJobNow(id: $id) {
    disposition
    run {
      id
      jobId
      triggerKind
      requester {
        userId
        sessionId
        deviceId
        role
        isSystem
      }
      state
      queuedAtMs
      startedAtMs
      finishedAtMs
      progressPercent
      progressMessage
      progressDetailJson
      heartbeatAtMs
      supportsCancellation
      timeoutAtMs
      inputJson
      resultSummaryJson
      errorCode
      errorMessage
    }
  }
}
"#;

pub const JOB_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchJobEvents($filter: JobEventFilterInput) {
  jobEvents(filter: $filter) {
    kind
    sequence
    occurredAtMs
    job {
      id
      displayName
      registrationState
    }
    run {
      id
      jobId
      triggerKind
      requester {
        userId
        sessionId
        deviceId
        role
        isSystem
      }
      state
      queuedAtMs
      startedAtMs
      finishedAtMs
      progressPercent
      progressMessage
      progressDetailJson
      heartbeatAtMs
      supportsCancellation
      timeoutAtMs
      inputJson
      resultSummaryJson
      errorCode
      errorMessage
    }
  }
}
"#;

pub const JOB_EVENT_HISTORY_QUERY: &str = r#"
query LoadJobEventHistory($input: JobEventHistoryInputType) {
  jobEventHistory(input: $input) {
    kind
    sequence
    occurredAtMs
    job {
      id
      displayName
      registrationState
    }
    run {
      id
      jobId
      triggerKind
      requester {
        userId
        sessionId
        deviceId
        role
        isSystem
      }
      state
      queuedAtMs
      startedAtMs
      finishedAtMs
      progressPercent
      progressMessage
      progressDetailJson
      heartbeatAtMs
      supportsCancellation
      timeoutAtMs
      inputJson
      resultSummaryJson
      errorCode
      errorMessage
    }
  }
}
"#;
