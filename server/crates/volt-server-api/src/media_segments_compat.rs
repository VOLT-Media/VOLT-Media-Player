use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<MediaSegmentResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaSegmentResponse {}

pub(crate) async fn item_segments_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match actor.user_id() {
        Some(user_id) => user_id,
        None => return StatusCode::UNAUTHORIZED.into_response(),
    };
    if let Err(response) = validate_segment_types(raw_query.as_deref()) {
        return response;
    }
    if let Err(response) =
        crate::items_compat::ensure_item_visible(&state, &actor, user_id, item_id.as_str())
    {
        return response;
    }

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index: 0,
        }),
    )
        .into_response()
}

fn validate_segment_types(raw_query: Option<&str>) -> std::result::Result<(), Response> {
    let Some(raw_query) = raw_query else {
        return Ok(());
    };

    for value in raw_query.split('&').filter_map(segment_type_query_value) {
        for value in value.split(',') {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if value.parse::<u8>().is_ok_and(|kind| kind <= 5) || is_known_segment_type(value) {
                continue;
            }
            return Err(StatusCode::BAD_REQUEST.into_response());
        }
    }
    Ok(())
}

fn segment_type_query_value(pair: &str) -> Option<&str> {
    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
    key.eq_ignore_ascii_case("includeSegmentTypes")
        .then_some(value)
}

fn is_known_segment_type(value: &str) -> bool {
    [
        "Unknown",
        "Commercial",
        "Preview",
        "Recap",
        "Outro",
        "Intro",
    ]
    .iter()
    .any(|kind| value.eq_ignore_ascii_case(kind))
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        warn!("unauthenticated jellyfin-compatible media segments request");
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
