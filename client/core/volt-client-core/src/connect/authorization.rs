//! Client authorisation: request a pairing code, poll until an admin approves,
//! carrying the private install token from the initial request. The server
//! grants data access only after approval.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Header that carries the client token on HTTP and GraphQL requests.
/// Browsers use the `volt_client` HttpOnly cookie set by the server instead.
pub const CLIENT_TOKEN_HEADER: &str = "X-Volt-Client";
/// GraphQL websocket `connection_init` payload key for the client token.
pub const CLIENT_TOKEN_CONNECTION_PARAM: &str = "clientToken";
/// GraphQL error code returned for every non-public operation without an
/// approved client token.
pub const CLIENT_NOT_AUTHORIZED_CODE: &str = "CLIENT_NOT_AUTHORIZED";

pub const POLL_INITIAL_DELAY: Duration = Duration::from_secs(3);
pub const POLL_MAX_DELAY: Duration = Duration::from_secs(15);

pub const REQUEST_CLIENT_AUTHORIZATION_MUTATION: &str = r#"
mutation RequestClientAuthorization($input: ClientAuthorizationInput!) {
  requestClientAuthorization(input: $input) {
    state
    pairingCode
    clientToken
    pollAfterSeconds
  }
}
"#;

pub const CLIENT_AUTHORIZATION_STATUS_QUERY: &str = r#"
query ClientAuthorizationStatus($clientDeviceId: String!) {
  clientAuthorizationStatus(clientDeviceId: $clientDeviceId) {
    state
    pairingCode
    clientToken
    pollAfterSeconds
  }
}
"#;

pub const SERVER_IDENTITY_QUERY: &str = r#"
query LoadServerIdentity {
  serverIdentity {
    id
    name
    version
    ownerSetupRequired
    accountCreationAllowed
  }
}
"#;

pub const CREATE_ACCOUNT_MUTATION: &str = r#"
mutation CreateAccount($input: CreateAccountInput!) {
  createAccount(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
      access {
        global
        libraries {
          libraryId
          actions
        }
        devices {
          deviceId
          actions
        }
        sessions {
          sessionId
          actions
        }
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    refreshToken
    accessTokenExpiresAtMs
  }
}
"#;

pub const CREATE_ACCOUNT_BROWSER_MUTATION: &str = r#"
mutation CreateAccountBrowser($input: CreateAccountInput!) {
  createAccountBrowser(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
    }
    access {
      global
      libraries {
        libraryId
        actions
      }
      devices {
        deviceId
        actions
      }
      sessions {
        sessionId
        actions
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    accessTokenExpiresAtMs
  }
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientAuthorizationState {
    Pending,
    Approved,
    Denied,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthorizationRequest {
    pub state: ClientAuthorizationState,
    #[serde(default)]
    pub pairing_code: Option<String>,
    /// Issued once, when requesting approval (including pending requests).
    #[serde(default)]
    pub client_token: Option<String>,
    #[serde(default = "default_poll_after_seconds")]
    pub poll_after_seconds: u32,
}

fn default_poll_after_seconds() -> u32 {
    POLL_INITIAL_DELAY.as_secs() as u32
}

impl ClientAuthorizationRequest {
    /// Decode from GraphQL `data` for either the request mutation or the
    /// status query.
    pub fn from_graphql_data(data: &Value) -> Option<Self> {
        let payload = data
            .get("requestClientAuthorization")
            .or_else(|| data.get("clientAuthorizationStatus"))?;
        serde_json::from_value(payload.clone()).ok()
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self.state, ClientAuthorizationState::Pending)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthorizationInput {
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
}

impl ClientAuthorizationInput {
    pub fn variables(&self) -> Value {
        json!({ "input": self })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerIdentity {
    pub id: String,
    pub name: String,
    pub version: String,
    pub owner_setup_required: bool,
    pub account_creation_allowed: bool,
}

impl ServerIdentity {
    pub fn from_graphql_data(data: &Value) -> Option<Self> {
        serde_json::from_value(data.get("serverIdentity")?.clone()).ok()
    }
}

/// Poll cadence for `clientAuthorizationStatus`: 3 s, growing by half each
/// attempt, capped at 15 s. A larger server hint (`pollAfterSeconds`) wins,
/// still capped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollBackoff {
    attempt: u32,
}

impl PollBackoff {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    /// Delay before the next poll; advances the attempt counter.
    pub fn next_delay(&mut self, server_hint_seconds: Option<u32>) -> Duration {
        let delay = poll_delay(self.attempt, server_hint_seconds);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}

/// Pure form of [`PollBackoff::next_delay`] for bindings that keep the
/// attempt counter themselves.
pub fn poll_delay(attempt: u32, server_hint_seconds: Option<u32>) -> Duration {
    let initial = POLL_INITIAL_DELAY.as_millis() as u64;
    let max = POLL_MAX_DELAY.as_millis() as u64;
    let mut backoff = initial;
    for _ in 0..attempt.min(16) {
        backoff = (backoff * 3 / 2).min(max);
    }
    let hint = u64::from(server_hint_seconds.unwrap_or(0)) * 1000;
    Duration::from_millis(backoff.max(hint).clamp(initial, max))
}

/// Storage hook for client tokens. Each binding persists them somewhere
/// appropriate (secure storage on native, an HttpOnly cookie in browsers);
/// the core only needs load/save/clear keyed by server.
pub trait ClientTokenStore {
    fn load(&self, server_key: &str) -> Option<String>;
    fn save(&self, server_key: &str, token: &str);
    fn clear(&self, server_key: &str);
}

/// In-memory [`ClientTokenStore`] for tests and short-lived runtimes.
#[derive(Debug, Default)]
pub struct MemoryClientTokenStore {
    tokens: Mutex<BTreeMap<String, String>>,
}

impl ClientTokenStore for MemoryClientTokenStore {
    fn load(&self, server_key: &str) -> Option<String> {
        self.tokens.lock().ok()?.get(server_key).cloned()
    }

    fn save(&self, server_key: &str, token: &str) {
        if let Ok(mut tokens) = self.tokens.lock() {
            tokens.insert(server_key.to_string(), token.to_string());
        }
    }

    fn clear(&self, server_key: &str) {
        if let Ok(mut tokens) = self.tokens.lock() {
            tokens.remove(server_key);
        }
    }
}

/// Extra headers every request to a server must carry.
pub fn client_token_headers(client_token: Option<&str>) -> Vec<(&'static str, String)> {
    client_token
        .filter(|token| !token.trim().is_empty())
        .map(|token| vec![(CLIENT_TOKEN_HEADER, token.to_string())])
        .unwrap_or_default()
}

/// Websocket `connection_init` payload for GraphQL subscriptions.
pub fn subscription_connection_params(access_token: &str, client_token: Option<&str>) -> Value {
    let mut params = json!({ "accessToken": access_token });
    if let Some(token) = client_token.filter(|token| !token.trim().is_empty()) {
        params[CLIENT_TOKEN_CONNECTION_PARAM] = json!(token);
    }
    params
}

/// Whether a GraphQL error list means the client itself is not (or no longer)
/// authorised, as opposed to the user session.
pub fn is_client_not_authorized(errors: &[Value]) -> bool {
    errors.iter().any(|error| {
        error
            .get("extensions")
            .and_then(|extensions| extensions.get("code"))
            .and_then(Value::as_str)
            == Some(CLIENT_NOT_AUTHORIZED_CODE)
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::{
        ClientAuthorizationRequest, ClientAuthorizationState, ClientTokenStore,
        MemoryClientTokenStore, PollBackoff, ServerIdentity, client_token_headers,
        is_client_not_authorized, poll_delay, subscription_connection_params,
    };

    #[test]
    fn poll_backoff_grows_from_three_to_fifteen_seconds() {
        let mut backoff = PollBackoff::new();
        let delays: Vec<u64> = (0..7)
            .map(|_| backoff.next_delay(None).as_millis() as u64)
            .collect();
        assert_eq!(delays, vec![3000, 4500, 6750, 10125, 15000, 15000, 15000]);
        assert_eq!(backoff.attempt(), 7);
        backoff.reset();
        assert_eq!(backoff.next_delay(None), Duration::from_secs(3));
    }

    #[test]
    fn server_hint_can_slow_polling_but_never_past_the_cap() {
        assert_eq!(poll_delay(0, Some(10)), Duration::from_secs(10));
        assert_eq!(poll_delay(0, Some(60)), Duration::from_secs(15));
        assert_eq!(poll_delay(0, Some(1)), Duration::from_secs(3));
    }

    #[test]
    fn decodes_pending_and_approved_requests() {
        let pending = ClientAuthorizationRequest::from_graphql_data(&json!({
            "requestClientAuthorization": {
                "state": "PENDING",
                "pairingCode": "K7P-4QX",
                "clientToken": null,
                "pollAfterSeconds": 3
            }
        }))
        .expect("pending request");
        assert_eq!(pending.state, ClientAuthorizationState::Pending);
        assert_eq!(pending.pairing_code.as_deref(), Some("K7P-4QX"));
        assert!(!pending.is_terminal());

        let approved = ClientAuthorizationRequest::from_graphql_data(&json!({
            "clientAuthorizationStatus": {
                "state": "APPROVED",
                "clientToken": "client-token",
                "pollAfterSeconds": 3
            }
        }))
        .expect("approved request");
        assert_eq!(approved.state, ClientAuthorizationState::Approved);
        assert_eq!(approved.client_token.as_deref(), Some("client-token"));
        assert!(approved.is_terminal());
    }

    #[test]
    fn decodes_server_identity() {
        let identity = ServerIdentity::from_graphql_data(&json!({
            "serverIdentity": {
                "id": "srv_1",
                "name": "Den",
                "version": "0.4.0",
                "ownerSetupRequired": false,
                "accountCreationAllowed": true
            }
        }))
        .expect("identity");
        assert!(identity.account_creation_allowed);
        assert_eq!(identity.name, "Den");
    }

    #[test]
    fn client_token_is_sent_as_header_and_websocket_param() {
        assert_eq!(
            client_token_headers(Some("tok")),
            vec![("X-Volt-Client", "tok".to_string())]
        );
        assert!(client_token_headers(Some("  ")).is_empty());
        assert!(client_token_headers(None).is_empty());

        let params = subscription_connection_params("access", Some("tok"));
        assert_eq!(params["accessToken"], "access");
        assert_eq!(params["clientToken"], "tok");
        assert!(
            subscription_connection_params("access", None)
                .get("clientToken")
                .is_none()
        );
    }

    #[test]
    fn memory_token_store_is_keyed_by_server() {
        let store = MemoryClientTokenStore::default();
        store.save("srv_a", "a");
        store.save("srv_b", "b");
        store.clear("srv_a");
        assert_eq!(store.load("srv_a"), None);
        assert_eq!(store.load("srv_b").as_deref(), Some("b"));
    }

    #[test]
    fn detects_client_not_authorized_errors() {
        assert!(is_client_not_authorized(&[json!({
            "message": "client not authorized",
            "extensions": { "code": "CLIENT_NOT_AUTHORIZED" }
        })]));
        assert!(!is_client_not_authorized(&[json!({
            "message": "expired",
            "extensions": { "code": "UNAUTHENTICATED" }
        })]));
    }
}
