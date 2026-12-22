use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;

use crate::schema::ApiState;

use super::authenticated_actor;

pub(crate) async fn delete_item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if uuid::Uuid::parse_str(&item_id).is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state
        .app
        .delete_library_media_item(&actor, item_id.as_str())
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => delete_error(error, "delete item"),
    }
}

pub(crate) async fn delete_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let item_ids = item_ids(raw_query.as_deref());
    // Check every id first, so that a bad one does not stop the delete half way.
    if item_ids.is_empty()
        || item_ids
            .iter()
            .any(|item_id| uuid::Uuid::parse_str(item_id).is_err())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    for item_id in item_ids {
        if let Err(error) = state
            .app
            .delete_library_media_item(&actor, item_id.as_str())
        {
            return delete_error(error, "delete items");
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

fn item_ids(raw_query: Option<&str>) -> Vec<String> {
    let Some(raw_query) = raw_query else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case("ids") {
            continue;
        }
        ids.extend(comma_values(&value));
    }
    ids
}

fn comma_values(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn delete_error(error: anyhow::Error, context: &'static str) -> Response {
    let message = error.to_string();
    if message == "item not found" {
        return StatusCode::NOT_FOUND.into_response();
    }
    if message.contains("authentication required") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if message == "forbidden" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    warn!(%error, context, "jellyfin-compatible item delete failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}
