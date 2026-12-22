use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use volt_model::audit::{REFRESH_FAILED_TOPIC, SIGN_IN_FAILED_TOPIC};
use volt_model::identity::access::ViewerAccess;
use volt_model::identity::events::{SESSION_REFRESHED_TOPIC, SESSION_STARTED_TOPIC};
use volt_model::identity::session::SessionSummary;
use volt_model::identity::user::UserAccount;
use volt_model::library::{
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC, LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
};
use volt_model::playback::PLAYBACK_BOOKMARK_UPDATED_TOPIC;

use crate::ClientConfig;
use crate::auth::session::AuthState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserSessionState {
    pub viewer: UserAccount,
    pub access: ViewerAccess,
    pub session: SessionSummary,
    pub access_token: String,
    pub access_token_expires_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEventKind {
    AuthChanged,
    DataInvalidated,
    ConnectionStateChanged,
    PlayerShellChanged,
    PlaybackControllerChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationScope {
    Identity,
    Sessions,
    Devices,
    Library,
    LibraryRoots,
    Playback,
    Personalization,
    Collections,
    Playlists,
    Artifacts,
    Artwork,
    Jobs,
    Audit,
    Operations,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    SignedOut,
    Restoring,
    Ready,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerShellState {
    Unauthenticated,
    Idle,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSnapshot {
    pub is_authenticated: bool,
    pub viewer: Option<UserAccount>,
    pub access: ViewerAccess,
    pub session: Option<SessionSummary>,
    pub access_token: Option<String>,
    pub access_token_expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionSnapshot {
    pub state: ConnectionState,
    pub last_error: Option<String>,
    pub invalidated_scopes: Vec<InvalidationScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerShellSnapshot {
    pub state: PlayerShellState,
}

#[derive(Debug, Clone)]
pub struct RuntimeCore {
    config: ClientConfig,
    auth: AuthState,
    connection_state: ConnectionState,
    last_error: Option<String>,
    invalidated_scopes: BTreeSet<InvalidationScope>,
    player_shell_state: PlayerShellState,
}

impl RuntimeCore {
    pub fn new(config: ClientConfig) -> Self {
        Self {
            config,
            auth: AuthState::default(),
            connection_state: ConnectionState::SignedOut,
            last_error: None,
            invalidated_scopes: BTreeSet::new(),
            player_shell_state: PlayerShellState::Unauthenticated,
        }
    }

    pub fn endpoint(&self) -> &str {
        &self.config.endpoint
    }

    pub fn subscriptions_url(&self) -> String {
        format!("{}/graphql", self.config.endpoint.trim_end_matches('/'))
    }

    pub fn auth_snapshot(&self) -> AuthSnapshot {
        AuthSnapshot {
            is_authenticated: self.auth.is_authenticated(),
            viewer: self.auth.viewer().cloned(),
            access: self.auth.viewer_access().clone(),
            session: self.auth.session().cloned(),
            access_token: self.auth.access_token().map(ToString::to_string),
            access_token_expires_at_ms: self.auth.access_token_expires_at_ms(),
        }
    }

    pub fn connection_snapshot(&self) -> ConnectionSnapshot {
        ConnectionSnapshot {
            state: self.connection_state,
            last_error: self.last_error.clone(),
            invalidated_scopes: self.invalidated_scopes.iter().copied().collect(),
        }
    }

    pub fn player_shell_snapshot(&self) -> PlayerShellSnapshot {
        PlayerShellSnapshot {
            state: self.player_shell_state,
        }
    }

    pub fn apply_browser_session(&mut self, payload: BrowserSessionState) {
        self.auth.seed_browser_authenticated(payload);
        self.connection_state = ConnectionState::Ready;
        self.last_error = None;
        self.player_shell_state = PlayerShellState::Idle;
    }

    pub fn mark_restoring(&mut self) {
        self.connection_state = ConnectionState::Restoring;
        self.last_error = None;
    }

    pub fn clear_auth(&mut self) {
        self.auth.clear();
        self.connection_state = ConnectionState::SignedOut;
        self.last_error = None;
        self.invalidated_scopes.clear();
        self.player_shell_state = PlayerShellState::Unauthenticated;
    }

    pub fn mark_error(&mut self, error: impl Into<String>) {
        self.connection_state = ConnectionState::Error;
        self.last_error = Some(error.into());
    }

    pub fn set_player_shell_unavailable(&mut self) {
        self.player_shell_state = if self.auth.is_authenticated() {
            PlayerShellState::Unavailable
        } else {
            PlayerShellState::Unauthenticated
        };
    }

    pub fn set_player_shell_idle(&mut self) {
        self.player_shell_state = if self.auth.is_authenticated() {
            PlayerShellState::Idle
        } else {
            PlayerShellState::Unauthenticated
        };
    }

    pub fn clear_scope(&mut self, scope: InvalidationScope) {
        self.invalidated_scopes.remove(&scope);
    }

    pub fn invalidate(&mut self, scope: InvalidationScope) {
        self.invalidated_scopes.insert(scope);
    }

    pub fn invalidate_for_event_topic(&mut self, topic: &str) -> Vec<InvalidationScope> {
        let scopes: &[InvalidationScope] = if topic == "identity.profile_settings_updated" {
            &[InvalidationScope::Identity, InvalidationScope::Sessions, InvalidationScope::Library,
              InvalidationScope::Personalization, InvalidationScope::Playback, InvalidationScope::Audit]
        } else if matches!(
            topic,
            SESSION_STARTED_TOPIC
                | SESSION_REFRESHED_TOPIC
                | SIGN_IN_FAILED_TOPIC
                | REFRESH_FAILED_TOPIC
        ) {
            // Routine: every open app renews its session. Nobody's account or permissions
            // changed, so other viewers must not reload what they are looking at.
            &[InvalidationScope::Sessions, InvalidationScope::Audit]
        } else if topic.starts_with("identity.") {
            &[
                InvalidationScope::Identity,
                InvalidationScope::Sessions,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("device.") {
            &[
                InvalidationScope::Devices,
                InvalidationScope::Sessions,
                InvalidationScope::Audit,
            ]
        } else if is_artifact_event_topic(topic) {
            &[
                InvalidationScope::Artifacts,
                InvalidationScope::Library,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("library.") {
            &[
                InvalidationScope::Library,
                InvalidationScope::LibraryRoots,
                InvalidationScope::Audit,
            ]
        } else if topic == PLAYBACK_BOOKMARK_UPDATED_TOPIC {
            &[
                InvalidationScope::Playback,
                InvalidationScope::Personalization,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("playback.") {
            &[InvalidationScope::Playback, InvalidationScope::Audit]
        } else if topic.starts_with("personalization.") {
            &[InvalidationScope::Personalization, InvalidationScope::Audit]
        } else if topic.starts_with("collections.") {
            &[
                InvalidationScope::Collections,
                InvalidationScope::Library,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("playlists.") {
            &[
                InvalidationScope::Playlists,
                InvalidationScope::Library,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("artwork.") {
            &[
                InvalidationScope::Artwork,
                InvalidationScope::Library,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("jobs.") {
            &[
                InvalidationScope::Jobs,
                InvalidationScope::Operations,
                InvalidationScope::Audit,
            ]
        } else if topic.starts_with("operations.") {
            &[InvalidationScope::Operations, InvalidationScope::Audit]
        } else if topic.starts_with("search.") {
            &[InvalidationScope::Search]
        } else if topic.starts_with("security.") {
            &[InvalidationScope::Audit]
        } else {
            &[]
        };

        for scope in scopes {
            self.invalidated_scopes.insert(*scope);
        }
        scopes.to_vec()
    }
}

fn is_artifact_event_topic(topic: &str) -> bool {
    matches!(
        topic,
        LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC
            | LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC
            | LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC
            | LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC
            | LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC
    )
}

#[cfg(test)]
mod tests {
    use volt_model::identity::events::{SESSION_REFRESHED_TOPIC, SESSION_STARTED_TOPIC};
    use volt_model::common::time::TimestampMs;
    use volt_model::identity::access::{
        GlobalEntitlement, LibraryAccess, LibraryAction, ViewerAccess,
    };
    use volt_model::identity::ids::{DeviceId, LibraryId, SessionId, UserId};
    use volt_model::identity::policy::UserPolicy;
    use volt_model::identity::session::{AuthenticationMethod, SessionSummary};
    use volt_model::identity::user::{UserAccount, UserProfile};

    use super::{
        BrowserSessionState, ConnectionState, InvalidationScope, PlayerShellState, RuntimeCore,
    };
    use crate::ClientConfig;

    fn browser_session() -> BrowserSessionState {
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
            last_seen_at: TimestampMs(42),
            revoked: false,
        };

        BrowserSessionState {
            viewer,
            access: ViewerAccess {
                global: vec![GlobalEntitlement::LibraryAdmin],
                libraries: vec![LibraryAccess {
                    library_id: LibraryId::new(),
                    actions: vec![LibraryAction::Browse],
                }],
                devices: Vec::new(),
                sessions: Vec::new(),
            },
            session,
            access_token: "access-token".to_string(),
            access_token_expires_at_ms: 123,
        }
    }

    #[test]
    fn applying_browser_session_updates_auth_and_player_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        runtime.apply_browser_session(browser_session());

        assert!(runtime.auth_snapshot().is_authenticated);
        assert_eq!(runtime.connection_snapshot().state, ConnectionState::Ready);
        assert_eq!(
            runtime.player_shell_snapshot().state,
            PlayerShellState::Idle
        );
    }

    #[test]
    fn clear_auth_resets_runtime_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());
        runtime.apply_browser_session(browser_session());
        runtime.invalidate(InvalidationScope::Audit);

        runtime.clear_auth();

        assert!(!runtime.auth_snapshot().is_authenticated);
        assert_eq!(
            runtime.connection_snapshot().state,
            ConnectionState::SignedOut
        );
        assert!(runtime.connection_snapshot().invalidated_scopes.is_empty());
        assert_eq!(
            runtime.player_shell_snapshot().state,
            PlayerShellState::Unauthenticated
        );
    }

    #[test]
    fn a_routine_session_renewal_does_not_invalidate_accounts() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());
        for topic in [SESSION_STARTED_TOPIC, SESSION_REFRESHED_TOPIC] {
            assert_eq!(
                runtime.invalidate_for_event_topic(topic),
                vec![InvalidationScope::Sessions, InvalidationScope::Audit]
            );
        }
    }

    #[test]
    fn event_topics_map_to_expected_invalidation_scopes() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("identity.user_updated");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Identity,
                InvalidationScope::Sessions,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Identity)
        );
    }

    #[test]
    fn device_event_topics_invalidate_device_session_and_audit_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("device.renamed");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Devices,
                InvalidationScope::Sessions,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Devices)
        );
    }

    #[test]
    fn playback_bookmark_events_invalidate_playback_personalization_and_audit_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("playback.bookmark_updated");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Playback,
                InvalidationScope::Personalization,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Personalization)
        );
    }

    #[test]
    fn product_domain_event_topics_invalidate_matching_client_scopes() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("collections.collection.created");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Collections,
                InvalidationScope::Library,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Collections)
        );
    }

    #[test]
    fn artifact_event_topics_invalidate_artifacts_library_and_audit_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("library.subtitle_artifact_uploaded");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Artifacts,
                InvalidationScope::Library,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Artifacts)
        );
    }

    #[test]
    fn job_event_topics_invalidate_jobs_operations_and_audit_state() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());

        let scopes = runtime.invalidate_for_event_topic("jobs.job_run_completed");

        assert_eq!(
            scopes,
            vec![
                InvalidationScope::Jobs,
                InvalidationScope::Operations,
                InvalidationScope::Audit
            ]
        );
        assert!(
            runtime
                .connection_snapshot()
                .invalidated_scopes
                .contains(&InvalidationScope::Jobs)
        );
    }

    #[test]
    fn player_shell_can_be_marked_unavailable() {
        let mut runtime = RuntimeCore::new(ClientConfig::default());
        runtime.apply_browser_session(browser_session());

        runtime.set_player_shell_unavailable();

        assert_eq!(
            runtime.player_shell_snapshot().state,
            PlayerShellState::Unavailable
        );
    }
}
