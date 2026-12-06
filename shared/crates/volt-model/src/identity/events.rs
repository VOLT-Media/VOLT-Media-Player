use serde::{Deserialize, Serialize};

use crate::identity::access::{DeviceAction, GlobalEntitlement, LibraryAction, SessionAction};
use crate::identity::ids::{SessionId, UserId};
use crate::identity::policy::UserPolicy;
use crate::identity::session::SessionSummary;
use crate::identity::user::UserProfile;

pub const USER_BOOTSTRAPPED_TOPIC: &str = "identity.user_bootstrapped";
pub const USER_CREATED_TOPIC: &str = "identity.user_created";
pub const USER_UPDATED_TOPIC: &str = "identity.user_updated";
pub const USER_DELETED_TOPIC: &str = "identity.user_deleted";
pub const USER_POLICY_UPDATED_TOPIC: &str = "identity.user_policy_updated";
pub const PASSWORD_CHANGED_TOPIC: &str = "identity.password_changed";
pub const JWT_SIGNING_KEY_ROTATED_TOPIC: &str = "identity.jwt_signing_key_rotated";
pub const SESSION_STARTED_TOPIC: &str = "identity.session_started";
pub const SESSION_REFRESHED_TOPIC: &str = "identity.session_refreshed";
pub const SESSION_REVOKED_TOPIC: &str = "identity.session_revoked";
pub const USER_SESSIONS_REVOKED_TOPIC: &str = "identity.user_sessions_revoked";
pub const GLOBAL_ENTITLEMENT_GRANTED_TOPIC: &str = "identity.global_entitlement_granted";
pub const SCOPED_ENTITLEMENT_GRANTED_TOPIC: &str = "identity.scoped_entitlement_granted";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserBootstrapped {
    pub user: UserProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserCreated {
    pub user: UserProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserUpdated {
    pub user: UserProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDeleted {
    pub user: UserProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicyUpdated {
    pub user_id: UserId,
    pub policy: UserPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordChanged {
    pub user_id: UserId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwtSigningKeyRotated {
    pub rotated_by_user_id: Option<UserId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStarted {
    pub viewer: UserProfile,
    pub session: SessionSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRefreshed {
    pub user_id: UserId,
    pub session: SessionSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRevoked {
    pub user_id: UserId,
    pub session_id: SessionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSessionsRevoked {
    pub user_id: UserId,
    pub revoked_session_count: u32,
    pub except_session_id: Option<SessionId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalEntitlementGranted {
    pub user_id: UserId,
    pub entitlement: GlobalEntitlement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "resource_kind",
    content = "entitlement",
    rename_all = "snake_case"
)]
pub enum ScopedEntitlementValue {
    Library(LibraryAction),
    Device(DeviceAction),
    Session(SessionAction),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedEntitlementGranted {
    pub user_id: UserId,
    pub resource_id: String,
    pub entitlement: ScopedEntitlementValue,
}
