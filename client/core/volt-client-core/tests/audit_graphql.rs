use volt_client_core::audit::graphql::{LOAD_AUDIT_LOG_HISTORY_QUERY, LOAD_AUDIT_LOG_QUERY};

#[test]
fn load_audit_log_query_requests_operator_activity_context() {
    assert!(LOAD_AUDIT_LOG_QUERY.contains("auditLog"));
    assert!(LOAD_AUDIT_LOG_QUERY.contains("eventSequence"));
    assert!(LOAD_AUDIT_LOG_QUERY.contains("correlationId"));
    assert!(LOAD_AUDIT_LOG_QUERY.contains("summaryJson"));
}

#[test]
fn load_audit_log_history_query_requests_reconnectable_activity_context() {
    assert!(LOAD_AUDIT_LOG_HISTORY_QUERY.contains("auditLogHistory"));
    assert!(LOAD_AUDIT_LOG_HISTORY_QUERY.contains("eventSequence"));
    assert!(LOAD_AUDIT_LOG_HISTORY_QUERY.contains("occurredAtMs"));
    assert!(LOAD_AUDIT_LOG_HISTORY_QUERY.contains("summaryJson"));
}
