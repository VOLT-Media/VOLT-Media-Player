use volt_client_core::operations::graphql::{
    LOAD_EVENT_LOG_STATS_QUERY, LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
    LOAD_MEDIA_RUNTIME_STATUS_QUERY, LOAD_OPERATIONS_DASHBOARD_QUERY, LOAD_REQUEST_HISTORY_QUERY,
    LOAD_RESOURCE_HISTORY_QUERY, OPERATIONS_EVENT_HISTORY_QUERY, OPERATIONS_EVENTS_SUBSCRIPTION,
    REVALIDATE_HARDWARE_ACCELERATION_MUTATION, SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
};

#[test]
fn load_operations_dashboard_query_requests_health_and_streaming_state() {
    assert!(LOAD_OPERATIONS_DASHBOARD_QUERY.contains("operationsDashboard"));
    assert!(LOAD_OPERATIONS_DASHBOARD_QUERY.contains("databaseOk"));
    assert!(LOAD_OPERATIONS_DASHBOARD_QUERY.contains("activeHlsWorkers"));
}

#[test]
fn event_log_stats_query_requests_bounded_retention_state() {
    assert!(LOAD_EVENT_LOG_STATS_QUERY.contains("eventLogStats"));
    assert!(LOAD_EVENT_LOG_STATS_QUERY.contains("retainedEventCount"));
    assert!(LOAD_EVENT_LOG_STATS_QUERY.contains("nextLiveSequence"));
    assert!(LOAD_EVENT_LOG_STATS_QUERY.contains("databaseFileSizeBytes"));
}

#[test]
fn history_queries_request_bounded_operational_points() {
    assert!(LOAD_RESOURCE_HISTORY_QUERY.contains("OperationsHistoryInputType"));
    assert!(LOAD_RESOURCE_HISTORY_QUERY.contains("cpuPercent"));
    assert!(LOAD_REQUEST_HISTORY_QUERY.contains("requestCount"));
}

#[test]
fn media_runtime_status_query_requests_backend_capabilities() {
    assert!(LOAD_MEDIA_RUNTIME_STATUS_QUERY.contains("mediaRuntimeStatus"));
    assert!(LOAD_MEDIA_RUNTIME_STATUS_QUERY.contains("canHlsTranscode"));
    assert!(LOAD_MEDIA_RUNTIME_STATUS_QUERY.contains("streamWorker"));
}

#[test]
fn hardware_acceleration_documents_request_policy_and_recommendation() {
    assert!(LOAD_HARDWARE_ACCELERATION_STATUS_QUERY.contains("hardwareAccelerationStatus"));
    assert!(SET_HARDWARE_ACCELERATION_POLICY_MUTATION.contains("setHardwareAccelerationPolicy"));
    assert!(REVALIDATE_HARDWARE_ACCELERATION_MUTATION.contains("revalidateHardwareAcceleration"));
    assert!(LOAD_HARDWARE_ACCELERATION_STATUS_QUERY.contains("selectionReason"));
}

#[test]
fn operations_events_subscription_requests_reconnectable_event_shape() {
    assert!(OPERATIONS_EVENTS_SUBSCRIPTION.contains("operationsEvents"));
    assert!(OPERATIONS_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(OPERATIONS_EVENTS_SUBSCRIPTION.contains("eventKind"));
}

#[test]
fn operations_event_history_query_requests_replayable_event_shape() {
    assert!(OPERATIONS_EVENT_HISTORY_QUERY.contains("operationsEventHistory"));
    assert!(OPERATIONS_EVENT_HISTORY_QUERY.contains("sequence"));
    assert!(OPERATIONS_EVENT_HISTORY_QUERY.contains("eventKind"));
    assert!(OPERATIONS_EVENT_HISTORY_QUERY.contains("hardwareAccelerationStatus"));
}
