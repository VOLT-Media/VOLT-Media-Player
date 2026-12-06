use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickConnectQuery {
    #[serde(default, alias = "Secret")]
    secret: Option<String>,
    #[serde(default, alias = "Code")]
    code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QuickConnectRequest {
    #[serde(default, alias = "secret")]
    secret: Option<String>,
}

pub(crate) async fn enabled_handler() -> Response {
    (StatusCode::OK, Json(false)).into_response()
}

pub(crate) async fn initiate_handler() -> Response {
    disabled_response()
}

pub(crate) async fn connect_handler(Query(query): Query<QuickConnectQuery>) -> Response {
    if normalized_value(query.secret.as_deref()).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    disabled_response()
}

pub(crate) async fn authorize_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<QuickConnectQuery>,
) -> Response {
    if authenticated_actor(&state, &headers, peer_addr).is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if normalized_value(query.code.as_deref()).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    disabled_response()
}

pub(crate) async fn authenticate_with_quick_connect_handler(
    Json(request): Json<QuickConnectRequest>,
) -> Response {
    if normalized_value(request.secret.as_deref()).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    disabled_response()
}

fn disabled_response() -> Response {
    (StatusCode::UNAUTHORIZED, "Quick connect is disabled").into_response()
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn normalized_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}
