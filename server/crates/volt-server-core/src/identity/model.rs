use serde::{Deserialize, Serialize};
use thiserror::Error;
use volt_model::common::time::TimestampMs;
use volt_model::identity::access::{
    AssignableRole, DeviceAction, GlobalEntitlement, LibraryAction, Role, ScopedResourceKind,
    SessionAction,
};
use volt_model::identity::ids::{DeviceId, SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{AuthenticationMethod, SessionSummary};
use volt_model::identity::user::{UserAccount, UserProfile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRegistration {
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInCommand {
    pub username: String,
    pub password: String,
    pub device: DeviceRegistration,
    pub request_is_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshSessionCommand {
    pub refresh_token: String,
    pub request_is_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateUserCommand {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub role: AssignableRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateUserDisplayNameCommand {
    pub user_id: UserId,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateUserNameCommand {
    pub user_id: UserId,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetUserRoleCommand {
    pub user_id: UserId,
    pub role: AssignableRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetUserDisabledCommand {
    pub user_id: UserId,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetUserPolicyCommand {
    pub user_id: UserId,
    pub policy: UserPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeMyPasswordCommand {
    pub current_password: String,
    pub new_password: String,
    pub request_is_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetUserPasswordCommand {
    pub user_id: UserId,
    pub new_password: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteUserCommand {
    pub user_id: UserId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantGlobalEntitlementCommand {
    pub user_id: UserId,
    pub entitlement: GlobalEntitlement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopedEntitlement {
    Library(LibraryAction),
    Device(DeviceAction),
    Session(SessionAction),
}

impl ScopedEntitlement {
    pub fn resource_kind(&self) -> ScopedResourceKind {
        match self {
            Self::Library(_) => ScopedResourceKind::Library,
            Self::Device(_) => ScopedResourceKind::Device,
            Self::Session(_) => ScopedResourceKind::Session,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Library(LibraryAction::Browse) => "browse",
            Self::Library(LibraryAction::Play) => "play",
            Self::Library(LibraryAction::Download) => "download",
            Self::Library(LibraryAction::MetadataManage) => "metadata_manage",
            Self::Library(LibraryAction::DeleteContent) => "delete_content",
            Self::Library(LibraryAction::Manage) => "manage",
            Self::Device(DeviceAction::Use) => "use",
            Self::Device(DeviceAction::Manage) => "manage",
            Self::Session(SessionAction::View) => "view",
            Self::Session(SessionAction::Control) => "control",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantScopedEntitlementCommand {
    pub user_id: UserId,
    pub resource_kind: ScopedResourceKind,
    pub resource_id: String,
    pub entitlement: ScopedEntitlement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedSession {
    pub viewer: UserAccount,
    pub policy: UserPolicy,
    pub session: SessionSummary,
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredUser {
    pub user: UserProfile,
    pub policy: UserPolicy,
}

impl StoredUser {
    pub fn account(&self) -> UserAccount {
        UserAccount {
            profile: self.user.clone(),
            policy: self.policy.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSession {
    pub summary: SessionSummary,
    pub user_id: UserId,
    pub created_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordCredentialRecord {
    pub password_hash: String,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshTokenRecord {
    pub token_id: String,
    pub session_id: SessionId,
    pub token_hash: String,
    pub expires_at: TimestampMs,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    pub sub: String,
    pub sid: String,
    pub did: String,
    pub exp: usize,
    pub iat: usize,
    #[serde(default)]
    pub iat_ms: Option<u64>,
    pub jti: String,
    pub iss: String,
    pub aud: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBundle {
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCreation {
    pub viewer: UserAccount,
    pub policy: UserPolicy,
    pub session: SessionSummary,
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordChangeOutcome {
    pub authenticated: AuthenticatedSession,
    pub revoked_session_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdentityAuthError {
    #[error("invalid username or password")]
    InvalidCredentials,
    #[error("invalid refresh token")]
    InvalidRefreshToken,
    #[error("refresh token has been revoked or expired")]
    RefreshTokenRevokedOrExpired,
    #[error("session refresh window has expired")]
    SessionRefreshWindowExpired,
    #[error("session has been revoked")]
    SessionRevoked,
    #[error("user is disabled")]
    UserDisabled,
    #[error("remote access is not allowed")]
    RemoteAccessDenied,
    #[error("This account is signed in on as many devices as it is allowed. Sign out on another device first, or ask the person who runs the server.")]
    MaxActiveSessionsExceeded,
    #[error("access token is no longer valid")]
    AccessTokenNoLongerValid,
}

impl IdentityAuthError {
    pub fn sign_in_reason_code(self) -> Option<&'static str> {
        match self {
            Self::InvalidCredentials => Some("invalid_credentials"),
            Self::UserDisabled => Some("user_disabled"),
            Self::RemoteAccessDenied => Some("remote_access_denied"),
            Self::MaxActiveSessionsExceeded => Some("max_active_sessions_exceeded"),
            Self::InvalidRefreshToken
            | Self::RefreshTokenRevokedOrExpired
            | Self::SessionRefreshWindowExpired
            | Self::SessionRevoked
            | Self::AccessTokenNoLongerValid => None,
        }
    }

    pub fn refresh_reason_code(self) -> Option<&'static str> {
        match self {
            Self::InvalidRefreshToken => Some("invalid_refresh_token"),
            Self::RefreshTokenRevokedOrExpired | Self::SessionRefreshWindowExpired => {
                Some("refresh_token_revoked_or_expired")
            }
            Self::SessionRevoked => Some("revoked_session"),
            Self::UserDisabled => Some("user_disabled"),
            Self::RemoteAccessDenied => Some("remote_access_denied"),
            Self::MaxActiveSessionsExceeded => Some("max_active_sessions_exceeded"),
            Self::InvalidCredentials | Self::AccessTokenNoLongerValid => None,
        }
    }
}

pub const ACCESS_TOKEN_TTL_SECS: u64 = 8 * 60 * 60;
pub const REFRESH_TOKEN_TTL_MS: u64 = 180 * 24 * 60 * 60 * 1000;
pub const REFRESH_SESSION_MAX_LIFETIME_MS: u64 = REFRESH_TOKEN_TTL_MS;
pub const JWT_ISSUER: &str = "volt";
pub const JWT_AUDIENCE: &str = "volt-clients";

pub fn session_summary(
    id: SessionId,
    user_id: UserId,
    device_id: DeviceId,
    authentication_method: AuthenticationMethod,
    last_seen_at: TimestampMs,
    revoked: bool,
) -> SessionSummary {
    SessionSummary {
        id,
        user_id,
        device_id,
        authentication_method,
        last_seen_at,
        revoked,
    }
}

pub const MAX_USERNAME_CHARS: usize = 64;
pub const MIN_SELF_SERVICE_PASSWORD_CHARS: usize = 8;

/// Validation failures shared by every account-creation path (admin, CLI and
/// self-service), so callers can report stable error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccountValidationError {
    #[error("username must be 1-64 characters without control characters")]
    InvalidUsername,
    #[error("username is already taken")]
    UsernameTaken,
    #[error("password must be at least 8 characters")]
    PasswordTooShort,
    #[error("That password is easy to guess. Choose a less common one.")]
    PasswordTooCommon,
    #[error("account creation is not allowed on this server")]
    AccountCreationDisabled,
}

impl AccountValidationError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidUsername => "INVALID_USERNAME",
            Self::UsernameTaken => "USERNAME_TAKEN",
            Self::PasswordTooShort => "PASSWORD_TOO_SHORT",
            Self::PasswordTooCommon => "PASSWORD_TOO_COMMON",
            Self::AccountCreationDisabled => "ACCOUNT_CREATION_DISABLED",
        }
    }
}

/// Guards on role and access changes that keep the server administrable.
///
/// The first account initially owns the server. After a transfer, owner
/// protections follow the persisted ownership record. The owner is always
/// an admin: nobody can demote, disable or delete it. Independently, the last
/// enabled admin can never be demoted, disabled or deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AdminGuardError {
    #[error("the server owner is always an admin and cannot be demoted, disabled or deleted")]
    OwnerProtected,
    #[error("the last enabled admin cannot be demoted, disabled or deleted")]
    LastAdmin,
    #[error("only admins can grant or change the admin role")]
    AdminRequired,
}

impl AdminGuardError {
    pub fn code(self) -> &'static str {
        match self {
            Self::OwnerProtected => "OWNER_PROTECTED",
            Self::LastAdmin => "LAST_ADMIN",
            Self::AdminRequired => "FORBIDDEN",
        }
    }

    /// Stable snake_case reason recorded on denied audit rows.
    pub fn reason_code(self) -> &'static str {
        match self {
            Self::OwnerProtected => "owner_protected",
            Self::LastAdmin => "last_admin",
            Self::AdminRequired => "admin_required",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateAccountCommand {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub device: DeviceRegistration,
    pub request_is_remote: bool,
}
