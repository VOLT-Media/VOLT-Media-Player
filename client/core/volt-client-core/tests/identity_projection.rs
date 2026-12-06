use volt_client_core::identity::projection::{
    AuthenticationMethodSnapshot, CurrentSessionSnapshot, GlobalEntitlementSnapshot, RoleSnapshot,
    SessionDeviceSnapshot, SessionEventHistoryBatch, SessionEventKindSnapshot,
    SessionEventSnapshot, SessionListSnapshot, SessionProjectionState, SessionSnapshot,
    ViewerQuerySnapshot,
};

fn session(id: &str, user_id: &str, device_id: &str, last_seen_at_ms: &str) -> SessionSnapshot {
    SessionSnapshot {
        id: id.to_string(),
        user_id: user_id.to_string(),
        device_id: device_id.to_string(),
        authentication: AuthenticationMethodSnapshot::LocalPassword,
        last_seen_at_ms: last_seen_at_ms.to_string(),
        revoked: false,
        device: Some(SessionDeviceSnapshot {
            id: device_id.to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        }),
    }
}

fn event(
    sequence: u64,
    event_kind: SessionEventKindSnapshot,
    user_id: &str,
    session_id: Option<&str>,
    session: Option<SessionSnapshot>,
) -> SessionEventSnapshot {
    SessionEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        user_id: user_id.to_string(),
        session_id: session_id.map(str::to_string),
        session,
        revoked_session_count: None,
        except_session_id: None,
    }
}

fn session_payload(id: &str, user_id: &str, device_id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "userId": user_id,
        "deviceId": device_id,
        "authentication": "LOCAL_PASSWORD",
        "lastSeenAtMs": "1700",
        "revoked": false,
        "device": {
            "id": device_id,
            "name": "Owner Web",
            "platform": "web"
        }
    })
}

fn viewer_payload() -> serde_json::Value {
    serde_json::json!({
        "id": "user-1",
        "username": "owner",
        "displayName": "Owner",
        "disabled": false,
        "role": "ADMIN",
        "policy": {
            "remoteAccessAllowed": true,
            "playbackAllowed": true,
            "downloadAllowed": true,
            "transcodingAllowed": true,
            "maxActiveSessions": null
        },
        "access": {
            "global": ["USERS_READ", "OPERATIONS_READ"],
            "libraries": [{
                "libraryId": "library-1",
                "actions": ["BROWSE", "PLAY"]
            }],
            "devices": [{
                "deviceId": "device-1",
                "actions": ["USE"]
            }],
            "sessions": [{
                "sessionId": "session-1",
                "actions": ["VIEW", "CONTROL"]
            }]
        }
    })
}

#[test]
fn viewer_query_snapshot_decodes_viewer_access_and_session() {
    let data = serde_json::json!({
        "viewer": viewer_payload(),
        "session": session_payload("session-1", "user-1", "device-1")
    });

    let snapshot = ViewerQuerySnapshot::from_graphql_data(&data).expect("viewer should decode");

    assert_eq!(
        snapshot.viewer.as_ref().map(|viewer| viewer.role),
        Some(RoleSnapshot::Admin)
    );
    assert_eq!(
        snapshot
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.access.global.first())
            .copied(),
        Some(GlobalEntitlementSnapshot::UsersRead)
    );
    assert_eq!(
        snapshot.session.as_ref().map(|session| session.id.as_str()),
        Some("session-1")
    );
}

#[test]
fn viewer_query_snapshot_allows_anonymous_viewer_and_session() {
    let snapshot = ViewerQuerySnapshot::from_graphql_data(&serde_json::json!({
        "viewer": null,
        "session": null
    }))
    .expect("null viewer/session should decode");

    assert_eq!(snapshot.viewer, None);
    assert_eq!(snapshot.session, None);
}

#[test]
fn current_session_snapshot_decodes_graphql_response() {
    let data = serde_json::json!({
        "session": session_payload("session-1", "user-1", "device-1")
    });

    let snapshot = CurrentSessionSnapshot::from_graphql_data(&data).expect("session should decode");

    assert_eq!(
        snapshot
            .session
            .as_ref()
            .and_then(|session| session.device.as_ref())
            .map(|device| device.name.as_str()),
        Some("Owner Web")
    );
}

#[test]
fn session_list_snapshot_decodes_sessions() {
    let data = serde_json::json!({
        "sessions": [
            session_payload("session-1", "user-1", "device-1"),
            session_payload("session-2", "user-1", "device-2")
        ]
    });

    let snapshot = SessionListSnapshot::from_graphql_data(&data).expect("sessions should decode");

    assert_eq!(snapshot.sessions.len(), 2);
    assert_eq!(snapshot.sessions[1].device_id, "device-2");
}

#[test]
fn session_list_snapshot_rejects_missing_sessions_field() {
    let error = SessionListSnapshot::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing sessions field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include sessions"
    );
}

#[test]
fn session_projection_can_bootstrap_from_current_sessions() {
    let mut projection = SessionProjectionState::default();

    projection.replace_sessions([
        session("session-1", "user-1", "device-1", "1000"),
        session("session-2", "user-1", "device-2", "1100"),
    ]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("session-2")
            .expect("projected session")
            .session
            .device
            .as_ref()
            .map(|device| device.id.as_str()),
        Some("device-2")
    );
}

#[test]
fn session_projection_applies_started_and_refreshed_events() {
    let mut projection = SessionProjectionState::default();

    assert!(projection.apply_event(event(
        1,
        SessionEventKindSnapshot::Started,
        "user-1",
        Some("session-1"),
        Some(session("session-1", "user-1", "device-1", "1000")),
    )));
    assert!(projection.apply_event(event(
        2,
        SessionEventKindSnapshot::Refreshed,
        "user-1",
        Some("session-1"),
        Some(session("session-1", "user-1", "device-1", "2000")),
    )));

    let projected = projection.get("session-1").expect("projected session");
    assert_eq!(projected.sequence, 2);
    assert_eq!(projected.session.last_seen_at_ms, "2000");
    assert_eq!(projection.latest_sequence(), Some(2));
}

#[test]
fn session_projection_marks_session_revoked_from_revoked_event_snapshot() {
    let mut projection = SessionProjectionState::default();
    let mut revoked = session("session-1", "user-1", "device-1", "2000");
    revoked.revoked = true;

    projection.replace_session(session("session-1", "user-1", "device-1", "1000"));
    assert!(projection.apply_event(event(
        3,
        SessionEventKindSnapshot::Revoked,
        "user-1",
        Some("session-1"),
        Some(revoked),
    )));

    let projected = projection.get("session-1").expect("projected session");
    assert_eq!(projected.sequence, 3);
    assert!(projected.session.revoked);
}

#[test]
fn session_projection_marks_known_session_revoked_when_revoked_event_has_no_session_snapshot() {
    let mut projection = SessionProjectionState::default();

    projection.replace_session(session("session-1", "user-1", "device-1", "1000"));
    assert!(projection.apply_event(event(
        4,
        SessionEventKindSnapshot::Revoked,
        "user-1",
        Some("session-1"),
        None,
    )));

    assert!(
        projection
            .get("session-1")
            .expect("projected session")
            .session
            .revoked
    );
}

#[test]
fn session_projection_marks_user_sessions_revoked_except_preserved_session() {
    let mut projection = SessionProjectionState::default();

    projection.replace_sessions([
        session("session-1", "user-1", "device-1", "1000"),
        session("session-2", "user-1", "device-2", "1000"),
        session("session-3", "user-2", "device-3", "1000"),
    ]);
    let mut revoke_event = event(
        5,
        SessionEventKindSnapshot::UserSessionsRevoked,
        "user-1",
        None,
        None,
    );
    revoke_event.revoked_session_count = Some(1);
    revoke_event.except_session_id = Some("session-2".to_string());

    assert!(projection.apply_event(revoke_event));

    assert!(
        projection
            .get("session-1")
            .expect("projected session")
            .session
            .revoked
    );
    assert!(
        !projection
            .get("session-2")
            .expect("projected session")
            .session
            .revoked
    );
    assert!(
        !projection
            .get("session-3")
            .expect("projected session")
            .session
            .revoked
    );
}

#[test]
fn session_projection_ignores_stale_events_for_existing_sessions() {
    let mut projection = SessionProjectionState::default();

    assert!(projection.apply_event(event(
        8,
        SessionEventKindSnapshot::Refreshed,
        "user-1",
        Some("session-1"),
        Some(session("session-1", "user-1", "device-1", "8000")),
    )));
    assert!(!projection.apply_event(event(
        7,
        SessionEventKindSnapshot::Refreshed,
        "user-1",
        Some("session-1"),
        Some(session("session-1", "user-1", "device-1", "7000")),
    )));

    let projected = projection.get("session-1").expect("projected session");
    assert_eq!(projected.sequence, 8);
    assert_eq!(projected.session.last_seen_at_ms, "8000");
    assert_eq!(projection.latest_sequence(), Some(8));
}

#[test]
fn session_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "sessionEventHistory": [{
            "sequence": 9,
            "occurredAtMs": 900,
            "eventKind": "REFRESHED",
            "userId": "user-1",
            "sessionId": "session-1",
            "session": {
                "id": "session-1",
                "userId": "user-1",
                "deviceId": "device-1",
                "authentication": "LOCAL_PASSWORD",
                "lastSeenAtMs": "900",
                "revoked": false,
                "device": {
                    "id": "device-1",
                    "name": "Owner Web",
                    "platform": "web"
                }
            },
            "revokedSessionCount": null,
            "exceptSessionId": null
        }]
    });

    let (_, events) = SessionEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 9);
    assert_eq!(events[0].event_kind, SessionEventKindSnapshot::Refreshed);
    assert_eq!(
        events[0]
            .session
            .as_ref()
            .map(|session| session.id.as_str()),
        Some("session-1")
    );
}

#[test]
fn session_event_history_batch_decodes_user_sessions_revoked_history() {
    let data = serde_json::json!({
        "sessionEventHistory": [{
            "sequence": 10,
            "occurredAtMs": 1000,
            "eventKind": "USER_SESSIONS_REVOKED",
            "userId": "user-1",
            "sessionId": null,
            "session": null,
            "revokedSessionCount": 2,
            "exceptSessionId": "session-2"
        }]
    });

    let (_, events) = SessionEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(
        events[0].event_kind,
        SessionEventKindSnapshot::UserSessionsRevoked
    );
    assert_eq!(events[0].revoked_session_count, Some(2));
    assert_eq!(events[0].except_session_id.as_deref(), Some("session-2"));
}

#[test]
fn session_event_history_batch_rejects_missing_field() {
    let error = SessionEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL sessionEventHistory response did not include sessionEventHistory"
    );
}
