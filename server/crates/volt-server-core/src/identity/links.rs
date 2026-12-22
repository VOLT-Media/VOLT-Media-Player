//! Invitation and password reset links an administrator hands to one person.

use thiserror::Error;
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::LibraryId;
use volt_model::identity::ids::UserId;

pub const INVITE_CREATED_TOPIC: &str = "identity.invite_created";
pub const PASSWORD_RESET_LINK_CREATED_TOPIC: &str = "identity.password_reset_link_created";
pub const ACCOUNT_LINK_DELETED_TOPIC: &str = "identity.account_link_deleted";

pub const MAX_INVITE_LIFETIME_HOURS: u32 = 30 * 24;
pub const MAX_RESET_LIFETIME_HOURS: u32 = 72;
pub const MAX_INVITE_USES: u32 = 25;
pub const MAX_LINK_LABEL_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountLinkKind {
    Invite,
    PasswordReset,
}

impl AccountLinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invite => "invite",
            Self::PasswordReset => "password_reset",
        }
    }
}

/// Which libraries an invited person can watch from the moment they join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteLibraries {
    /// Every library the server has when the invitation is accepted.
    All,
    Selected(Vec<LibraryId>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateInviteCommand {
    /// A note for the administrator, such as who the link is for.
    pub label: Option<String>,
    pub expires_in_hours: u32,
    pub max_uses: u32,
    pub libraries: InviteLibraries,
}

/// A link as administrators see it. The secret is never part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLink {
    pub id: Uuid,
    pub kind: AccountLinkKind,
    pub label: Option<String>,
    /// The account a password reset link is for.
    pub user_id: Option<UserId>,
    pub libraries: InviteLibraries,
    pub max_uses: u32,
    pub used_count: u32,
    pub created_at: TimestampMs,
    pub expires_at: TimestampMs,
}

/// A new link. `token` is the only copy of the secret and is shown once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedAccountLink {
    pub link: AccountLink,
    pub token: String,
}

/// What the person holding a link may see before using it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLinkPreview {
    pub kind: AccountLinkKind,
    /// Display name of the administrator who made the link.
    pub created_by: Option<String>,
    /// The account being recovered. Only set for password reset links.
    pub username: Option<String>,
    pub expires_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptInviteCommand {
    pub token: String,
    pub username: String,
    pub display_name: String,
    pub password: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccountLinkError {
    #[error("This link has expired or was already used. Ask for a new one.")]
    Unavailable,
    #[error("The server owner blocked this device. Ask them to allow it first.")]
    DeviceBlocked,
    #[error("Choose at least one library for the invite.")]
    NoLibraries,
    #[error("You can only share libraries you can open yourself.")]
    LibraryNotAllowed,
    #[error("Choose an expiry within the allowed range.")]
    InvalidExpiry,
    #[error("An invite can be used by 1 to 25 people.")]
    InvalidUses,
    #[error("This account is turned off. Turn it on before sending a reset link.")]
    AccountDisabled,
}

impl AccountLinkError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "ACCOUNT_LINK_UNAVAILABLE",
            Self::DeviceBlocked => "DEVICE_BLOCKED",
            Self::LibraryNotAllowed => "FORBIDDEN",
            Self::NoLibraries | Self::InvalidExpiry | Self::InvalidUses | Self::AccountDisabled => {
                "BAD_USER_INPUT"
            }
        }
    }
}
