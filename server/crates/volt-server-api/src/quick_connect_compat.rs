//! Jellyfin-compatible Quick Connect: a device with no keyboard (a TV) shows a
//! short code and a QR link, a signed-in user approves the code from another
//! device, and the TV exchanges its private secret for a session.
//!
//! Pending requests live in memory only and expire after ten minutes, like
//! Jellyfin's. A secret can be exchanged for a session once.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use volt_model::identity::ids::UserId;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};
use crate::users::{
    CompatClientIdentity, approved_device_authentication_response, compat_client_identity,
};

const REQUEST_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_PENDING_REQUESTS: usize = 256;
const CODE_DIGITS: u32 = 6;

#[derive(Debug, Clone)]
struct PendingRequest {
    secret: String,
    code: String,
    identity: CompatClientIdentity,
    created: Instant,
    date_added: DateTime<Utc>,
    approved_by: Option<UserId>,
}

/// In-memory registry of pending Quick Connect requests, keyed by secret.
#[derive(Debug, Default)]
pub(crate) struct QuickConnectRegistry {
    requests: Mutex<HashMap<String, PendingRequest>>,
}

impl QuickConnectRegistry {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn prune(requests: &mut HashMap<String, PendingRequest>) {
        requests.retain(|_, request| request.created.elapsed() < REQUEST_TTL);
    }

    fn initiate(&self, identity: CompatClientIdentity) -> PendingRequest {
        let mut requests = self.requests.lock();
        Self::prune(&mut requests);
        if requests.len() >= MAX_PENDING_REQUESTS
            && let Some(oldest) = requests
                .values()
                .min_by_key(|request| request.created)
                .map(|request| request.secret.clone())
        {
            requests.remove(&oldest);
        }
        // A device that asks again replaces its earlier, still-pending code.
        requests.retain(|_, request| request.identity.device_id != identity.device_id);
        let code = loop {
            let code = random_code();
            if requests.values().all(|request| request.code != code) {
                break code;
            }
        };
        let request = PendingRequest {
            secret: random_secret(),
            code,
            identity,
            created: Instant::now(),
            date_added: Utc::now(),
            approved_by: None,
        };
        requests.insert(request.secret.clone(), request.clone());
        request
    }

    fn by_secret(&self, secret: &str) -> Option<PendingRequest> {
        let mut requests = self.requests.lock();
        Self::prune(&mut requests);
        requests.get(secret).cloned()
    }

    fn approve(&self, code: &str, user_id: UserId) -> bool {
        let mut requests = self.requests.lock();
        Self::prune(&mut requests);
        let code = normalize_code(code);
        match requests.values_mut().find(|request| request.code == code) {
            Some(request) => {
                request.approved_by = Some(user_id);
                true
            }
            None => false,
        }
    }

    /// Volt web client: the user who approved `secret`, consuming the request.
    pub(crate) fn take_approved_user(&self, secret: &str) -> Option<UserId> {
        self.take_approved(secret).map(|(user_id, _)| user_id)
    }

    /// Removes an approved request so its secret cannot be used twice.
    fn take_approved(&self, secret: &str) -> Option<(UserId, CompatClientIdentity)> {
        let mut requests = self.requests.lock();
        Self::prune(&mut requests);
        let user_id = requests.get(secret)?.approved_by?;
        let request = requests.remove(secret)?;
        Some((user_id, request.identity))
    }
}

fn random_code() -> String {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    format!(
        "{:0width$}",
        value % 10u32.pow(CODE_DIGITS),
        width = CODE_DIGITS as usize
    )
}

fn random_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn normalize_code(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickConnectQuery {
    #[serde(default, alias = "Secret")]
    secret: Option<String>,
    #[serde(default, alias = "Code")]
    code: Option<String>,
    #[serde(default, alias = "UserId")]
    user_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QuickConnectRequest {
    #[serde(default, alias = "secret")]
    secret: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QuickConnectResult {
    authenticated: bool,
    secret: String,
    code: String,
    device_id: String,
    device_name: String,
    app_name: String,
    app_version: String,
    date_added: String,
}

impl From<PendingRequest> for QuickConnectResult {
    fn from(request: PendingRequest) -> Self {
        Self {
            authenticated: request.approved_by.is_some(),
            secret: request.secret,
            code: request.code,
            device_id: request.identity.device_id,
            device_name: request.identity.device_name,
            app_name: request.identity.client,
            app_version: request.identity.version,
            date_added: request
                .date_added
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        }
    }
}

pub(crate) async fn enabled_handler() -> Response {
    (StatusCode::OK, Json(true)).into_response()
}

pub(crate) async fn initiate_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Response {
    let request = state
        .quick_connect
        .initiate(compat_client_identity(&headers));
    (StatusCode::OK, Json(QuickConnectResult::from(request))).into_response()
}

pub(crate) async fn connect_handler(
    State(state): State<ApiState>,
    Query(query): Query<QuickConnectQuery>,
) -> Response {
    let Some(secret) = normalized_value(query.secret.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match state.quick_connect.by_secret(secret) {
        Some(request) => (StatusCode::OK, Json(QuickConnectResult::from(request))).into_response(),
        None => (StatusCode::NOT_FOUND, "Unknown secret").into_response(),
    }
}

pub(crate) async fn authorize_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<QuickConnectQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(code) = normalized_value(query.code.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(actor_user) = actor.user_id() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    // Jellyfin lets an administrator approve a code for another user.
    let user_id = match normalized_value(query.user_id.as_deref()) {
        None => actor_user,
        Some(raw) => match raw.parse::<UserId>() {
            Ok(user_id) if user_id == actor_user => user_id,
            Ok(user_id) if actor.is_admin() => user_id,
            Ok(_) => return StatusCode::FORBIDDEN.into_response(),
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        },
    };
    if state.quick_connect.approve(code, user_id) {
        (StatusCode::OK, Json(true)).into_response()
    } else {
        (StatusCode::NOT_FOUND, "Unknown or expired code").into_response()
    }
}

pub(crate) async fn authenticate_with_quick_connect_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<QuickConnectRequest>,
) -> Response {
    let Some(secret) = normalized_value(request.secret.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match state.quick_connect.take_approved(secret) {
        Some((user_id, identity)) => {
            approved_device_authentication_response(&state, peer_addr, user_id, identity)
        }
        None => (
            StatusCode::UNAUTHORIZED,
            "Quick connect request is not approved",
        )
            .into_response(),
    }
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn normalized_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(device_id: &str) -> CompatClientIdentity {
        CompatClientIdentity {
            client: "Volt".into(),
            version: "1".into(),
            device_name: "Living room TV".into(),
            device_id: device_id.into(),
        }
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..100 {
            let code = random_code();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn secret_is_single_use_and_requires_approval() {
        let registry = QuickConnectRegistry::default();
        let request = registry.initiate(identity("tv-1"));
        assert!(registry.take_approved(&request.secret).is_none());
        let user = UserId::new();
        assert!(registry.approve(
            &format!("{} {}", &request.code[..3], &request.code[3..]),
            user
        ));
        assert!(
            registry
                .by_secret(&request.secret)
                .unwrap()
                .approved_by
                .is_some()
        );
        assert_eq!(registry.take_approved(&request.secret).unwrap().0, user);
        assert!(registry.take_approved(&request.secret).is_none());
    }

    #[test]
    fn a_device_asking_again_replaces_its_code() {
        let registry = QuickConnectRegistry::default();
        let first = registry.initiate(identity("tv-1"));
        let second = registry.initiate(identity("tv-1"));
        assert!(registry.by_secret(&first.secret).is_none());
        assert!(registry.by_secret(&second.secret).is_some());
    }
}
