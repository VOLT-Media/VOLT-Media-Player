pub const LOAD_AUDIT_LOG_QUERY: &str = r#"
query LoadAuditLog($filter: AuditLogFilterInput, $page: ConnectionPageInput) {
  auditLog(filter: $filter, page: $page) {
    totalCount
    nodes {
      eventSequence
      eventId
      eventTopic
      occurredAtMs
      correlationId
      category
      action
      outcome
      origin
      actor {
        userId
        sessionId
        deviceId
        role
        isSystem
        requestIsRemote
      }
      resource {
        kind
        id
      }
      target {
        kind
        id
      }
      summaryJson
    }
  }
}
"#;

pub const LOAD_AUDIT_LOG_HISTORY_QUERY: &str = r#"
query LoadAuditLogHistory($input: AuditLogHistoryInput) {
  auditLogHistory(input: $input) {
    eventSequence
    eventId
    eventTopic
    occurredAtMs
    correlationId
    category
    action
    outcome
    origin
    actor {
      userId
      sessionId
      deviceId
      role
      isSystem
      requestIsRemote
    }
    resource {
      kind
      id
    }
    target {
      kind
      id
    }
    summaryJson
  }
}
"#;
