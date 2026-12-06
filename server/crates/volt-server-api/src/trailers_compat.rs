use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_model::identity::ids::UserId;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrailersQuery {
    #[serde(default, alias = "userId", alias = "UserId")]
    user_id: Option<String>,
    #[serde(default, alias = "startIndex", alias = "StartIndex")]
    start_index: Option<i64>,
    #[serde(default, alias = "Limit")]
    limit: Option<i64>,
    #[serde(
        default,
        alias = "enableTotalRecordCount",
        alias = "EnableTotalRecordCount"
    )]
    enable_total_record_count: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<serde_json::Value>,
    total_record_count: u64,
    start_index: u32,
}

pub(crate) async fn trailers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<TrailersQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }
    let start_index = match non_negative_u32(query.start_index) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if let Err(response) = optional_non_negative_u32(query.limit) {
        return response;
    }
    let _enable_total_record_count = query.enable_total_record_count;

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index,
        }),
    )
        .into_response()
}

fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<(), Response> {
    let Some(user_id) = normalized_query_value(requested_user_id) else {
        return Ok(());
    };
    let user_id = user_id
        .parse::<UserId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    if actor.is_system || actor.user_id() == Some(user_id) {
        return Ok(());
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible trailers");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn non_negative_u32(value: Option<i64>) -> std::result::Result<u32, Response> {
    match value {
        Some(value) if value < 0 => Err(StatusCode::BAD_REQUEST.into_response()),
        Some(value) => u32::try_from(value).map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => Ok(0),
    }
}

fn optional_non_negative_u32(value: Option<i64>) -> std::result::Result<Option<u32>, Response> {
    match value {
        Some(value) if value < 0 => Err(StatusCode::BAD_REQUEST.into_response()),
        Some(value) => u32::try_from(value)
            .map(Some)
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => Ok(None),
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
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
