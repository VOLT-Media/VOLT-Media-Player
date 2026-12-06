use volt_client_core::auth::session::AuthState;
use volt_model::common::time::TimestampMs;
use volt_model::identity::access::{
    DeviceAccess, GlobalEntitlement, LibraryAccess, LibraryAction, SessionAccess, SessionAction,
    ViewerAccess,
};
use volt_model::identity::ids::{DeviceId, LibraryId, SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{
    AuthenticationMethod, SessionAuthenticationPayload, SessionSummary,
};
use volt_model::identity::user::{UserAccount, UserProfile};

fn auth_payload() -> SessionAuthenticationPayload {
    let viewer = UserAccount {
        profile: UserProfile {
            id: UserId::new(),
            username: "owner".to_string(),
            display_name: "Owner".to_string(),
            role: volt_model::identity::access::Role::Admin,
            disabled: false,
        },
        policy: UserPolicy::default(),
    };
    let session = SessionSummary {
        id: SessionId::new(),
        user_id: viewer.profile.id,
        device_id: DeviceId::new(),
        authentication_method: AuthenticationMethod::LocalPassword,
        last_seen_at: TimestampMs(123_456),
        revoked: false,
    };

    SessionAuthenticationPayload {
        viewer,
        access: ViewerAccess {
            global: vec![GlobalEntitlement::LibraryAdmin],
            libraries: vec![LibraryAccess {
                library_id: LibraryId::new(),
                actions: vec![LibraryAction::Browse, LibraryAction::Manage],
            }],
            devices: vec![DeviceAccess {
                device_id: session.device_id,
                actions: vec![volt_model::identity::access::DeviceAction::Use],
            }],
            sessions: vec![SessionAccess {
                session_id: session.id,
                actions: vec![SessionAction::View, SessionAction::Control],
            }],
        },
        session,
        access_token: "access-token".to_string(),
        refresh_token: "refresh-token".to_string(),
        access_token_expires_at: TimestampMs(654_321),
    }
}

#[test]
fn auth_state_seeds_from_sign_in_payload() {
    let payload = auth_payload();
    let mut state = AuthState::default();

    state.seed_authenticated(payload.clone());

    assert!(state.is_authenticated());
    assert_eq!(state.viewer(), Some(&payload.viewer));
    assert_eq!(state.session(), Some(&payload.session));
    assert_eq!(state.access_token(), Some("access-token"));
    assert_eq!(state.refresh_token(), Some("refresh-token"));
    assert_eq!(state.access_token_expires_at_ms(), Some(654_321));
    assert_eq!(state.viewer_access(), &payload.access);
}

#[test]
fn auth_state_clears_on_sign_out() {
    let mut state = AuthState::default();
    state.seed_authenticated(auth_payload());

    state.clear();

    assert!(!state.is_authenticated());
    assert_eq!(state.viewer(), None);
    assert_eq!(state.session(), None);
    assert_eq!(state.access_token(), None);
    assert_eq!(state.refresh_token(), None);
    assert_eq!(state.access_token_expires_at_ms(), None);
    assert_eq!(state.viewer_access(), &ViewerAccess::default());
}

#[test]
fn auth_state_prepares_bearer_header_from_current_access_token() {
    let mut state = AuthState::default();
    state.seed_authenticated(auth_payload());

    assert_eq!(
        state.authorization_header_value().as_deref(),
        Some("Bearer access-token")
    );
}

#[test]
fn refresh_replaces_existing_credentials_cleanly() {
    let mut state = AuthState::default();
    state.seed_authenticated(auth_payload());

    let mut refreshed = auth_payload();
    refreshed.access_token = "next-access-token".to_string();
    refreshed.refresh_token = "next-refresh-token".to_string();
    refreshed.access_token_expires_at = TimestampMs(777_777);
    refreshed.viewer.profile.display_name = "Owner Updated".to_string();
    state.seed_authenticated(refreshed.clone());

    assert_eq!(state.access_token(), Some("next-access-token"));
    assert_eq!(state.refresh_token(), Some("next-refresh-token"));
    assert_eq!(state.access_token_expires_at_ms(), Some(777_777));
    assert_eq!(state.viewer(), Some(&refreshed.viewer));
}
