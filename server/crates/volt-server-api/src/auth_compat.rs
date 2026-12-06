use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use volt_model::common::time::TimestampMs;
use volt_model::identity::auth::AuthProvider;
use volt_server_core::api_keys::model::ApiKey;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct NameIdPair {
    name: &'static str,
    id: &'static str,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateApiKeyQuery {
    app: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ApiKeysResponse {
    items: Vec<AuthenticationInfoResponse>,
    total_record_count: usize,
    start_index: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct AuthenticationInfoResponse {
    id: i64,
    access_token: String,
    device_id: String,
    app_name: String,
    app_version: String,
    device_name: String,
    user_id: String,
    is_active: bool,
    date_created: String,
    date_revoked: Option<String>,
    date_last_activity: String,
    user_name: String,
}

pub(crate) async fn auth_providers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let providers = state
        .app
        .auth_providers()
        .into_iter()
        .map(auth_provider_pair)
        .collect::<Vec<_>>();

    (StatusCode::OK, Json(providers)).into_response()
}

pub(crate) async fn password_reset_providers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let providers = vec![NameIdPair {
        name: "Default Password Reset Provider",
        id: "Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider",
    }];
    (StatusCode::OK, Json(providers)).into_response()
}

pub(crate) async fn api_keys_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let keys = match state.app.api_keys(&actor) {
        Ok(keys) => keys,
        Err(error) => {
            tracing::warn!(%error, "failed to list jellyfin-compatible API keys");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let items = keys
        .into_iter()
        .map(authentication_info)
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(ApiKeysResponse {
            total_record_count: items.len(),
            start_index: 0,
            items,
        }),
    )
        .into_response()
}

pub(crate) async fn create_api_key_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<CreateApiKeyQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(app_name) = query.app.as_deref() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match state.app.create_api_key(&actor, app_name) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            tracing::warn!(%error, "failed to create jellyfin-compatible API key");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn delete_api_key_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(access_token): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match state.app.delete_api_key(&actor, &access_token) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            tracing::warn!(%error, "failed to delete jellyfin-compatible API key");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn auth_provider_pair(provider: AuthProvider) -> NameIdPair {
    match provider {
        AuthProvider::LocalPassword => NameIdPair {
            name: "Default",
            id: "Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider",
        },
        AuthProvider::DeviceCode => NameIdPair {
            name: "Device Code",
            id: "Volt.Identity.DeviceCode",
        },
        AuthProvider::SessionToken => NameIdPair {
            name: "Session Token",
            id: "Volt.Identity.SessionToken",
        },
    }
}

fn authentication_info(key: ApiKey) -> AuthenticationInfoResponse {
    AuthenticationInfoResponse {
        id: key.id,
        access_token: key.access_token,
        device_id: String::new(),
        app_name: key.app_name,
        app_version: String::new(),
        device_name: String::new(),
        user_id: String::new(),
        is_active: true,
        date_created: timestamp_to_rfc3339(key.created_at),
        date_revoked: None,
        date_last_activity: timestamp_to_rfc3339(key.last_activity_at),
        user_name: String::new(),
    }
}

fn timestamp_to_rfc3339(timestamp: TimestampMs) -> String {
    i64::try_from(timestamp.0)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
