use anyhow::{Result, bail};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;

use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::clients::model::{
    AuthorizedClient, AutoApproval, CLIENT_APPROVED_TOPIC, CLIENT_AUTHORIZATION_REQUESTED_TOPIC,
    CLIENT_DENIED_TOPIC, CLIENT_LAST_SEEN_RESOLUTION_MS, CLIENT_REVOKED_TOPIC,
    ClientAuthorizationError, ClientAuthorizationOutcome, ClientAuthorizationRequestCommand,
    ClientAuthorizationRequested, ClientAuthorizationState, ClientDecided, ClientSelector,
    PAIRING_CODE_ALPHABET, PAIRING_CODE_LENGTH, SERVER_ACCESS_POLICY_UPDATED_TOPIC,
    ServerAccessPolicy, ServerAccessPolicyUpdate, ServerAccessPolicyUpdated, StoredClient,
    format_pairing_code, normalize_pairing_code,
};
use crate::clients::store::{
    ClientStore, revoke_sessions_for_client_device_tx, save_client_tx, save_policy_tx,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::{SqlTx, StoreDatastore};

const CLIENT_TOKEN_PREFIX: &str = "vc_";
const MAX_CLIENT_NAME_CHARS: usize = 120;
const PAIRING_CODE_ATTEMPTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientDecision {
    Approve,
    Deny,
    Revoke,
}

impl ClientDecision {
    fn target_state(self) -> ClientAuthorizationState {
        match self {
            Self::Approve => ClientAuthorizationState::Approved,
            Self::Deny => ClientAuthorizationState::Denied,
            Self::Revoke => ClientAuthorizationState::Revoked,
        }
    }

    fn audit_action(self) -> &'static str {
        match self {
            Self::Approve => "approve_client",
            Self::Deny => "deny_client",
            Self::Revoke => "revoke_client",
        }
    }

    fn topic(self) -> &'static str {
        match self {
            Self::Approve => CLIENT_APPROVED_TOPIC,
            Self::Deny => CLIENT_DENIED_TOPIC,
            Self::Revoke => CLIENT_REVOKED_TOPIC,
        }
    }

    fn allowed_from(self, state: ClientAuthorizationState) -> bool {
        use ClientAuthorizationState::{Approved, Denied, Pending, Revoked};
        match self {
            Self::Approve => matches!(state, Pending | Denied | Revoked),
            Self::Deny => matches!(state, Pending),
            Self::Revoke => matches!(state, Approved),
        }
    }
}

/// Result of a client-authorization change: the value plus any events committed
/// with it (empty when the call was an idempotent no-op).
#[derive(Debug, Clone)]
pub struct ClientCommit<T> {
    pub value: T,
    pub events: Vec<EventEnvelope>,
}

impl<T> ClientCommit<T> {
    fn unchanged(value: T) -> Self {
        Self {
            value,
            events: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClientAuthorizationService {
    store: ClientStore,
}

impl ClientAuthorizationService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: ClientStore::new(datastore),
        }
    }

    pub fn policy(&self) -> Result<ServerAccessPolicy> {
        self.store.load_policy()
    }

    pub fn set_policy_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        update: ServerAccessPolicyUpdate,
    ) -> Result<ClientCommit<ServerAccessPolicy>> {
        let current = self.store.load_policy()?;
        let policy = ServerAccessPolicy {
            account_creation_allowed: update
                .account_creation_allowed
                .unwrap_or(current.account_creation_allowed),
            trust_loopback_clients: update
                .trust_loopback_clients
                .unwrap_or(current.trust_loopback_clients),
        };
        if policy == current {
            return Ok(ClientCommit::unchanged(policy));
        }
        let action_context = action_context.clone();
        let event = self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                save_policy_tx(transaction, &policy, &current).await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    SERVER_ACCESS_POLICY_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(ServerAccessPolicyUpdated {
                        policy,
                        updated_by: audit_actor.user_id,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_server_access_policy".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "server_access_policy".to_string(),
                            id: "server".to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "account_creation_allowed": policy.account_creation_allowed,
                            "trust_loopback_clients": policy.trust_loopback_clients,
                        }),
                    },
                )
                .await?;
                Ok(event)
            })
        })?;
        Ok(ClientCommit {
            value: policy,
            events: vec![event],
        })
    }

    /// Records (or refreshes) an authorization request. Idempotent per
    /// `client_device_id`: a pending client keeps its pairing code, an approved client
    /// that still holds its token stays approved.
    pub fn request_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: ClientAuthorizationRequestCommand,
        auto_approval: Option<AutoApproval>,
    ) -> Result<ClientCommit<ClientAuthorizationOutcome>> {
        let client_device_id = command.client_device_id.trim().to_string();
        if client_device_id.is_empty() || client_device_id.len() > 256 || client_device_id.chars().any(char::is_control) {
            return Err(ClientAuthorizationError::InvalidClientDeviceId.into());
        }
        let name = bounded_label(&command.name, "Unknown client");
        let platform = bounded_label(&command.platform, "unknown");
        let existing = self.store.find_by_device_id(&client_device_id)?;

        if let Some(stored) = &existing {
            // Device IDs are public metadata, not credentials. Never hand out or
            // replace another install's token just because its ID is known.
            if !presented_token_matches(command.presented_token.as_deref(), stored) {
                return Err(ClientAuthorizationError::NotAuthorized.into());
            }
            match stored.client.state {
                ClientAuthorizationState::Approved => {
                    return Ok(ClientCommit::unchanged(ClientAuthorizationOutcome {
                        client: stored.client.clone(),
                        client_token: None,
                    }));
                }
                ClientAuthorizationState::Pending if auto_approval.is_none() => {
                    return Ok(ClientCommit::unchanged(ClientAuthorizationOutcome {
                        client: stored.client.clone(),
                        client_token: None,
                    }));
                }
                _ => {}
            }
        }

        let now = TimestampMs::now();
        let expected = existing.clone();
        let mut stored = existing.unwrap_or_else(|| StoredClient {
            client: AuthorizedClient {
                id: Uuid::now_v7(),
                client_device_id: client_device_id.clone(),
                name: String::new(),
                platform: String::new(),
                state: ClientAuthorizationState::Pending,
                pairing_code: None,
                requested_at: now,
                decided_at: None,
                decided_by: None,
                last_seen_at: None,
                remote_address: None,
            },
            token_hash: None,
            token_issued: false,
        });
        stored.client.name = name;
        stored.client.platform = platform;
        stored.client.remote_address = command.remote_address;
        stored.client.requested_at = now;
        stored.client.decided_by = None;

        // Issue the private credential to the original requester. It proves
        // ownership while pending, but the HTTP gate still requires Approved.
        let token = generate_client_token();
        stored.token_hash = Some(client_token_hash(&token));
        stored.token_issued = true;
        let client_token = Some(token);
        match auto_approval {
            Some(_) => {
                stored.client.state = ClientAuthorizationState::Approved;
                stored.client.pairing_code = None;
                stored.client.decided_at = Some(now);
                stored.client.last_seen_at = Some(now);
            }
            None => {
                stored.client.state = ClientAuthorizationState::Pending;
                stored.client.pairing_code = Some(self.new_pairing_code()?);
                stored.client.decided_at = None;
            }
        };

        let action_context = action_context.clone();
        let tx_stored = stored.clone();
        let events = self.store.with_transaction(move |transaction| {
            let stored = tx_stored.clone();
            let expected = expected.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                save_client_tx(transaction, &stored, expected.as_ref()).await?;
                let client = &stored.client;
                let requested = insert_event_log_row_tx(
                    transaction,
                    CLIENT_AUTHORIZATION_REQUESTED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(ClientAuthorizationRequested {
                        client_id: client.id,
                        client_device_id: client.client_device_id.clone(),
                        name: client.name.clone(),
                        platform: client.platform.clone(),
                    })?,
                )
                .await?;
                insert_client_audit_row(
                    transaction,
                    &requested,
                    &action_context,
                    audit_actor.clone(),
                    "request_client_authorization",
                    client,
                    json!({
                        "name": client.name,
                        "platform": client.platform,
                        "remote_address": client.remote_address,
                    }),
                )
                .await?;
                let mut events = vec![requested];
                if let Some(reason) = auto_approval {
                    let approved = insert_event_log_row_tx(
                        transaction,
                        CLIENT_APPROVED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(ClientDecided {
                            client_id: client.id,
                            client_device_id: client.client_device_id.clone(),
                            state: ClientAuthorizationState::Approved,
                            decided_by: None,
                            revoked_session_count: 0,
                        })?,
                    )
                    .await?;
                    insert_client_audit_row(
                        transaction,
                        &approved,
                        &action_context,
                        audit_actor,
                        "approve_client",
                        client,
                        json!({
                            "name": client.name,
                            "platform": client.platform,
                            "automatic": reason.as_str(),
                        }),
                    )
                    .await?;
                    events.push(approved);
                }
                Ok(events)
            })
        })?;

        Ok(ClientCommit {
            value: ClientAuthorizationOutcome {
                client: stored.client,
                client_token,
            },
            events,
        })
    }

    /// Polling never issues credentials or writes a stale client over a decision.
    pub fn status(&self, client_device_id: &str) -> Result<ClientAuthorizationOutcome> {
        let stored = self
            .store
            .find_by_device_id(client_device_id.trim())?
            .ok_or(ClientAuthorizationError::NotFound)?;
        Ok(ClientAuthorizationOutcome {
            client: stored.client,
            client_token: None,
        })
    }

    pub fn find_by_device_id(&self, client_device_id: &str) -> Result<Option<AuthorizedClient>> {
        Ok(self
            .store
            .find_by_device_id(client_device_id.trim())?
            .map(|stored| stored.client))
    }

    /// Resolves a presented client token to its client, whatever its state. Callers
    /// must check for `Approved` before trusting the request.
    pub fn find_by_token(&self, token: &str) -> Result<Option<AuthorizedClient>> {
        let token = token.trim();
        if !token.starts_with(CLIENT_TOKEN_PREFIX) {
            return Ok(None);
        }
        let Some(stored) = self.store.find_by_token_hash(&client_token_hash(token))? else {
            return Ok(None);
        };
        let mut client = stored.client;
        if client.state == ClientAuthorizationState::Approved {
            let now = TimestampMs::now();
            let stale = client.last_seen_at.is_none_or(|last_seen| {
                now.0.saturating_sub(last_seen.0) >= CLIENT_LAST_SEEN_RESOLUTION_MS
            });
            if stale {
                self.store.touch_last_seen(client.id, now)?;
                client.last_seen_at = Some(now);
            }
        }
        Ok(Some(client))
    }

    pub fn list(&self, state: Option<ClientAuthorizationState>) -> Result<Vec<AuthorizedClient>> {
        self.store.list(state)
    }

    pub fn find(&self, selector: &ClientSelector) -> Result<Option<AuthorizedClient>> {
        Ok(self.find_stored(selector)?.map(|stored| stored.client))
    }

    pub fn decide_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        selector: ClientSelector,
        decision: ClientDecision,
    ) -> Result<ClientCommit<AuthorizedClient>> {
        let mut stored = self
            .find_stored(&selector)?
            .ok_or(ClientAuthorizationError::NotFound)?;
        let expected = stored.clone();
        let target = decision.target_state();
        if stored.client.state == target {
            return Ok(ClientCommit::unchanged(stored.client));
        }
        if !decision.allowed_from(stored.client.state) {
            return Err(ClientAuthorizationError::InvalidTransition {
                from: stored.client.state.as_str(),
                to: target.as_str(),
            }
            .into());
        }

        let now = TimestampMs(TimestampMs::now().0.max(stored.client.decided_at.map_or(0, |at| at.0.saturating_add(1))));
        stored.client.state = target;
        stored.client.pairing_code = None;
        stored.client.decided_at = Some(now);
        stored.client.decided_by = audit_actor.user_id;
        // Keep the requester's private credential. Approval changes its access,
        // never the identity of the install that requested it.

        let action_context = action_context.clone();
        let tx_stored = stored.clone();
        let event = self.store.with_transaction(move |transaction| {
            let stored = tx_stored.clone();
            let expected = expected.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                save_client_tx(transaction, &stored, Some(&expected)).await?;
                let client = &stored.client;
                let revoked_session_count = if decision == ClientDecision::Revoke {
                    revoke_sessions_for_client_device_tx(transaction, &client.client_device_id)
                        .await?
                } else {
                    0
                };
                let event = insert_event_log_row_tx(
                    transaction,
                    decision.topic().to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(ClientDecided {
                        client_id: client.id,
                        client_device_id: client.client_device_id.clone(),
                        state: client.state,
                        decided_by: client.decided_by,
                        revoked_session_count,
                    })?,
                )
                .await?;
                insert_client_audit_row(
                    transaction,
                    &event,
                    &action_context,
                    audit_actor,
                    decision.audit_action(),
                    client,
                    json!({
                        "name": client.name,
                        "platform": client.platform,
                        "revoked_session_count": revoked_session_count,
                    }),
                )
                .await?;
                Ok(event)
            })
        })?;

        Ok(ClientCommit {
            value: stored.client,
            events: vec![event],
        })
    }

    fn find_stored(&self, selector: &ClientSelector) -> Result<Option<StoredClient>> {
        match selector {
            ClientSelector::Id(id) => self.store.find_by_id(*id),
            ClientSelector::PairingCode(code) => match normalize_pairing_code(code) {
                Some(code) => self.store.find_pending_by_pairing_code(&code),
                None => Ok(None),
            },
        }
    }

    fn new_pairing_code(&self) -> Result<String> {
        for _ in 0..PAIRING_CODE_ATTEMPTS {
            let code = generate_pairing_code();
            if !self.store.pairing_code_in_use(&code)? {
                return Ok(code);
            }
        }
        bail!("could not allocate a unique pairing code")
    }
}

async fn insert_client_audit_row(
    transaction: &mut SqlTx<'_>,
    event: &EventEnvelope,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    action: &str,
    client: &AuthorizedClient,
    summary_json: serde_json::Value,
) -> Result<()> {
    insert_audit_log_row_tx(
        transaction,
        event,
        &AuditInsertRow {
            category: AuditCategory::Identity,
            action: action.to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "client".to_string(),
                id: client.id.to_string(),
            }),
            target: None,
            summary_json,
        },
    )
    .await
}

fn presented_token_matches(presented: Option<&str>, stored: &StoredClient) -> bool {
    match (presented, stored.token_hash.as_deref()) {
        (Some(token), Some(hash)) => client_token_hash(token.trim()) == hash,
        _ => false,
    }
}

fn bounded_label(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    trimmed
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_CLIENT_NAME_CHARS)
        .collect()
}

fn generate_client_token() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    format!("{CLIENT_TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// Client tokens carry 256 bits of entropy, so a fast digest is sufficient and keeps
/// per-request verification cheap.
pub(crate) fn client_token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn generate_pairing_code() -> String {
    let mut compact = String::with_capacity(PAIRING_CODE_LENGTH);
    while compact.len() < PAIRING_CODE_LENGTH {
        let mut byte = [0_u8; 1];
        OsRng.fill_bytes(&mut byte);
        // Rejection sampling keeps the distribution uniform over the alphabet.
        let limit = (256 / PAIRING_CODE_ALPHABET.len()) * PAIRING_CODE_ALPHABET.len();
        if usize::from(byte[0]) < limit {
            compact.push(char::from(
                PAIRING_CODE_ALPHABET[usize::from(byte[0]) % PAIRING_CODE_ALPHABET.len()],
            ));
        }
    }
    format_pairing_code(&compact)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_pairing_codes_use_the_unambiguous_alphabet() {
        for _ in 0..64 {
            let code = generate_pairing_code();
            assert_eq!(code.len(), PAIRING_CODE_LENGTH + 1);
            assert_eq!(normalize_pairing_code(&code).as_deref(), Some(code.as_str()));
        }
    }

    #[test]
    fn client_tokens_are_prefixed_and_hash_deterministically() {
        let token = generate_client_token();
        assert!(token.starts_with(CLIENT_TOKEN_PREFIX));
        assert_eq!(client_token_hash(&token), client_token_hash(&token));
        assert_ne!(client_token_hash(&token), client_token_hash(&generate_client_token()));
    }
}
