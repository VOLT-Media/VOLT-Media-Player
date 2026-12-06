use volt_client_core::projection::event::{
    ADMIN_EVENTS_SUBSCRIPTION, CLIENT_INVALIDATION_HISTORY_QUERY,
    CLIENT_INVALIDATIONS_SUBSCRIPTION, EVENT_HISTORY_QUERY,
};

#[test]
fn event_history_query_requests_canonical_event_envelopes() {
    assert!(EVENT_HISTORY_QUERY.contains("eventHistory"));
    assert!(EVENT_HISTORY_QUERY.contains("payloadJson"));
    assert!(EVENT_HISTORY_QUERY.contains("correlationId"));
}

#[test]
fn admin_events_subscription_requests_canonical_event_envelopes() {
    assert!(ADMIN_EVENTS_SUBSCRIPTION.contains("events"));
    assert!(ADMIN_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(ADMIN_EVENTS_SUBSCRIPTION.contains("payloadJson"));
}

#[test]
fn client_invalidation_history_query_requests_runtime_scopes() {
    assert!(CLIENT_INVALIDATION_HISTORY_QUERY.contains("clientInvalidationHistory"));
    assert!(CLIENT_INVALIDATION_HISTORY_QUERY.contains("sequence"));
    assert!(CLIENT_INVALIDATION_HISTORY_QUERY.contains("scopes"));
}

#[test]
fn client_invalidations_subscription_requests_runtime_scopes() {
    assert!(CLIENT_INVALIDATIONS_SUBSCRIPTION.contains("clientInvalidations"));
    assert!(CLIENT_INVALIDATIONS_SUBSCRIPTION.contains("occurredAtMs"));
    assert!(CLIENT_INVALIDATIONS_SUBSCRIPTION.contains("scopes"));
}
