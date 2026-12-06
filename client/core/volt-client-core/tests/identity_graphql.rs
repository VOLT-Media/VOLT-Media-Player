use volt_client_core::identity::graphql::{
    CHANGE_MY_PASSWORD_MUTATION, LOAD_CURRENT_SESSION_QUERY, LOAD_SESSIONS_QUERY,
    LOAD_VIEWER_QUERY, REFRESH_SESSION_MUTATION, SESSION_EVENT_HISTORY_QUERY,
    SESSION_EVENTS_SUBSCRIPTION, SIGN_OUT_MUTATION,
};

#[test]
fn load_viewer_query_requests_access_and_session_device() {
    assert!(LOAD_VIEWER_QUERY.contains("viewer"));
    assert!(LOAD_VIEWER_QUERY.contains("access"));
    assert!(LOAD_VIEWER_QUERY.contains("device {"));
}

#[test]
fn load_current_session_query_requests_device_projection() {
    assert!(LOAD_CURRENT_SESSION_QUERY.contains("session"));
    assert!(LOAD_CURRENT_SESSION_QUERY.contains("authentication"));
    assert!(LOAD_CURRENT_SESSION_QUERY.contains("device {"));
}

#[test]
fn load_sessions_query_requests_known_session_projection() {
    assert!(LOAD_SESSIONS_QUERY.contains("sessions"));
    assert!(LOAD_SESSIONS_QUERY.contains("lastSeenAtMs"));
    assert!(LOAD_SESSIONS_QUERY.contains("device {"));
}

#[test]
fn session_events_subscription_requests_replayable_session_event_shape() {
    assert!(SESSION_EVENTS_SUBSCRIPTION.contains("sessionEvents"));
    assert!(SESSION_EVENTS_SUBSCRIPTION.contains("eventKind"));
    assert!(SESSION_EVENTS_SUBSCRIPTION.contains("exceptSessionId"));
}

#[test]
fn session_event_history_query_requests_reconnectable_session_event_shape() {
    assert!(SESSION_EVENT_HISTORY_QUERY.contains("sessionEventHistory"));
    assert!(SESSION_EVENT_HISTORY_QUERY.contains("SessionEventHistoryInputType"));
    assert!(SESSION_EVENT_HISTORY_QUERY.contains("exceptSessionId"));
}

#[test]
fn refresh_session_mutation_returns_refreshable_session_payload() {
    assert!(REFRESH_SESSION_MUTATION.contains("refreshSession"));
    assert!(REFRESH_SESSION_MUTATION.contains("refreshToken"));
    assert!(REFRESH_SESSION_MUTATION.contains("accessTokenExpiresAtMs"));
}

#[test]
fn sign_out_mutation_returns_session_revocation_result() {
    assert!(SIGN_OUT_MUTATION.contains("signOut"));
    assert!(SIGN_OUT_MUTATION.contains("sessionId"));
}

#[test]
fn change_my_password_mutation_returns_refreshable_session_payload() {
    assert!(CHANGE_MY_PASSWORD_MUTATION.contains("changeMyPassword"));
    assert!(CHANGE_MY_PASSWORD_MUTATION.contains("refreshToken"));
    assert!(CHANGE_MY_PASSWORD_MUTATION.contains("accessTokenExpiresAtMs"));
}
