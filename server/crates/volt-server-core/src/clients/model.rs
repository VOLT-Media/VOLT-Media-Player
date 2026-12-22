use std::str::FromStr;

use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;

pub const CLIENT_AUTHORIZATION_REQUESTED_TOPIC: &str = "identity.client_authorization_requested";
pub const CLIENT_APPROVED_TOPIC: &str = "identity.client_approved";
pub const CLIENT_DENIED_TOPIC: &str = "identity.client_denied";
pub const CLIENT_REVOKED_TOPIC: &str = "identity.client_revoked";
pub const SERVER_ACCESS_POLICY_UPDATED_TOPIC: &str = "identity.server_access_policy_updated";

/// Clients poll at this cadence while a request is pending; they back off on their own.
pub const PENDING_POLL_AFTER_SECONDS: u32 = 3;

/// Pairing codes avoid characters that are easy to confuse when read aloud or typed
/// (0/O, 1/I/L).
pub const PAIRING_CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub const PAIRING_CODE_LENGTH: usize = 6;

/// Approved clients refresh `last_seen_at` at most this often.
pub const CLIENT_LAST_SEEN_RESOLUTION_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuthorizationState {
    Pending,
    Approved,
    Denied,
    Revoked,
}

impl ClientAuthorizationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Revoked => "revoked",
        }
    }
}

impl FromStr for ClientAuthorizationState {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "denied" => Ok(Self::Denied),
            "revoked" => Ok(Self::Revoked),
            other => Err(anyhow!("unknown client authorization state {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedClient {
    pub id: Uuid,
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
    pub state: ClientAuthorizationState,
    pub pairing_code: Option<String>,
    pub requested_at: TimestampMs,
    pub decided_at: Option<TimestampMs>,
    pub decided_by: Option<UserId>,
    pub last_seen_at: Option<TimestampMs>,
    pub remote_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredClient {
    pub client: AuthorizedClient,
    pub token_hash: Option<String>,
    pub token_issued: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientAuthorizationRequestCommand {
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
    /// The existing `request_is_remote` classification (socket peer is not loopback).
    pub request_is_remote: bool,
    /// Loopback peer with no proxy forwarding headers; only these requests may be
    /// auto-approved.
    pub request_is_local: bool,
    pub remote_address: Option<String>,
    /// A client token the requester already holds, if any.
    pub presented_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoApproval {
    FirstRun,
    TrustedLoopback,
    /// The device holds a valid invite or password reset link.
    AccountLink,
}

impl AutoApproval {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstRun => "first_run",
            Self::TrustedLoopback => "trusted_loopback",
            Self::AccountLink => "account_link",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientAuthorizationOutcome {
    pub client: AuthorizedClient,
    /// Plaintext client token. Present only the first time it is handed out.
    pub client_token: Option<String>,
}

impl ClientAuthorizationOutcome {
    pub fn poll_after_seconds(&self) -> u32 {
        match self.client.state {
            ClientAuthorizationState::Pending => PENDING_POLL_AFTER_SECONDS,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientSelector {
    Id(Uuid),
    PairingCode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerAccessPolicy {
    pub account_creation_allowed: bool,
    pub trust_loopback_clients: bool,
}

impl Default for ServerAccessPolicy {
    fn default() -> Self {
        Self {
            account_creation_allowed: false,
            trust_loopback_clients: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerAccessPolicyUpdate {
    pub account_creation_allowed: Option<bool>,
    pub trust_loopback_clients: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ClientAuthorizationError {
    #[error("client is not authorized")]
    NotAuthorized,
    #[error("client authorization request was not found")]
    NotFound,
    #[error("client authorization request cannot move from {from} to {to}")]
    InvalidTransition { from: &'static str, to: &'static str },
    #[error("client authorization changed; retry the action")]
    StateChanged,
    #[error("client id or pairing code is required")]
    MissingSelector,
    #[error("client device id must contain 1–256 bytes and no control characters")]
    InvalidClientDeviceId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientAuthorizationRequested {
    pub client_id: Uuid,
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDecided {
    pub client_id: Uuid,
    pub client_device_id: String,
    pub state: ClientAuthorizationState,
    pub decided_by: Option<UserId>,
    pub revoked_session_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerAccessPolicyUpdated {
    pub policy: ServerAccessPolicy,
    pub updated_by: Option<UserId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerIdentity {
    pub id: String,
    pub name: String,
    pub version: String,
    pub owner_setup_required: bool,
    pub account_creation_allowed: bool,
}

pub const DEFAULT_SERVER_NAME: &str = "Volt";
pub const SERVER_VERSION: &str = crate::updates::CURRENT_VERSION;

/// Normalises user-entered pairing codes: case-insensitive, separators optional.
pub fn normalize_pairing_code(value: &str) -> Option<String> {
    let compact = value
        .chars()
        .filter(|character| !matches!(character, '-' | ' ' | '\t'))
        .map(|character| character.to_ascii_uppercase())
        .collect::<String>();
    if compact.len() != PAIRING_CODE_LENGTH
        || !compact
            .bytes()
            .all(|byte| PAIRING_CODE_ALPHABET.contains(&byte))
    {
        return None;
    }
    Some(format_pairing_code(&compact))
}

pub(crate) fn format_pairing_code(compact: &str) -> String {
    let (head, tail) = compact.split_at(PAIRING_CODE_LENGTH / 2);
    format!("{head}-{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_codes_normalise_case_and_separators() {
        assert_eq!(normalize_pairing_code("k7p4qx").as_deref(), Some("K7P-4QX"));
        assert_eq!(normalize_pairing_code("K7P-4QX").as_deref(), Some("K7P-4QX"));
        assert_eq!(normalize_pairing_code(" k7p 4qx ").as_deref(), Some("K7P-4QX"));
        assert_eq!(normalize_pairing_code("K7P-4Q0"), None);
        assert_eq!(normalize_pairing_code("K7P-4Q"), None);
    }
}
