use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{SecondsFormat, Utc};
use serde_json::Value;
use std::net::SocketAddr;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct NewGroupRequest {
    #[serde(default, alias = "groupName")]
    group_name: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct GroupInfoResponse {
    group_id: String,
    group_name: String,
    state: &'static str,
    participants: Vec<String>,
    last_updated_at: String,
}

pub(crate) async fn groups_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    match authenticated_actor(&state, &headers, peer_addr) {
        Ok(_) => (StatusCode::OK, Json(Vec::<Value>::new())).into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn group_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(group_id): AxumPath<String>,
) -> Response {
    if let Err(response) = authenticated_actor(&state, &headers, peer_addr) {
        return response;
    }
    if uuid::Uuid::parse_str(group_id.as_str()).is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn new_group_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    if let Err(response) = authenticated_actor(&state, &headers, peer_addr) {
        return response;
    }
    let body = match new_group_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let group_name = body.group_name.as_deref().unwrap_or_default().trim();
    if group_name.chars().count() > 200 {
        return StatusCode::BAD_REQUEST.into_response();
    }

    (
        StatusCode::OK,
        Json(GroupInfoResponse {
            group_id: uuid::Uuid::now_v7().to_string(),
            group_name: group_name.to_string(),
            state: "Idle",
            participants: Vec::new(),
            last_updated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        }),
    )
        .into_response()
}

pub(crate) async fn command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    match authenticated_actor(&state, &headers, peer_addr) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn body_required_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    if let Err(response) = authenticated_actor(&state, &headers, peer_addr) {
        return response;
    }
    if let Err(response) = sync_play_json_body(&body) {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn new_group_request_body(body: &[u8]) -> std::result::Result<NewGroupRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible sync play new group body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn sync_play_json_body(body: &[u8]) -> std::result::Result<Value, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible sync play command body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = request_actor(&state.app, headers, is_remote_request(peer_addr))?;
    if actor.user_id().is_none() {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
