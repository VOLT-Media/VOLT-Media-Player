use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct ChannelsQuery {
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<i64>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<Value>,
    total_record_count: u32,
    start_index: u32,
}

pub(crate) async fn channels_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    axum::extract::Query(query): axum::extract::Query<ChannelsQuery>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(empty_query_result(query.start_index))).into_response()
}

pub(crate) async fn features_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn channel_features_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_channel_id): AxumPath<String>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn channel_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_channel_id): AxumPath<String>,
    axum::extract::Query(query): axum::extract::Query<ChannelsQuery>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(empty_query_result(query.start_index))).into_response()
}

fn empty_query_result(start_index: Option<i64>) -> QueryResultResponse {
    QueryResultResponse {
        items: Vec::new(),
        total_record_count: 0,
        start_index: start_index
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0),
    }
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
