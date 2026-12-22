use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use volt_server_core::media_segments::detect::SegmentType;

use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<MediaSegmentResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaSegmentResponse {
    id: String,
    item_id: String,
    #[serde(rename = "Type")]
    kind: &'static str,
    start_ticks: u64,
    end_ticks: u64,
}

const TICKS_PER_MS: u64 = 10_000;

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
    let wanted = match validate_segment_types(raw_query.as_deref()) {
        Ok(wanted) => wanted,
        Err(response) => return response,
    };
    if let Err(response) =
        crate::items_compat::ensure_item_visible(&state, &actor, user_id, item_id.as_str())
    {
        return response;
    }

    // Item ids reach the store as the canonical hyphenated GUID.
    let canonical = uuid::Uuid::parse_str(item_id.trim())
        .map(|id| id.hyphenated().to_string())
        .unwrap_or_else(|_| item_id.clone());
    let app = state.app.clone();
    let segments = match tokio::task::spawn_blocking(move || app.media_segments(&canonical)).await {
        Ok(Ok(segments)) => segments,
        Ok(Err(error)) => {
            warn!(%error, item_id, "failed to load media segments");
            Vec::new()
        }
        Err(error) => {
            warn!(%error, item_id, "media segment task failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let items = segments
        .into_iter()
        .filter(|segment| wanted.is_empty() || wanted.contains(&segment.kind))
        .map(|segment| MediaSegmentResponse {
            id: segment.id,
            item_id: item_id.clone(),
            kind: segment.kind.as_str(),
            start_ticks: segment.start_ms * TICKS_PER_MS,
            end_ticks: segment.end_ms * TICKS_PER_MS,
        })
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            total_record_count: items.len() as u64,
            items,
            start_index: 0,
        }),
    )
        .into_response()
}

fn validate_segment_types(raw_query: Option<&str>) -> std::result::Result<Vec<SegmentType>, Response> {
    let mut wanted = Vec::new();
    let Some(raw_query) = raw_query else {
        return Ok(wanted);
    };

    for value in raw_query.split('&').filter_map(segment_type_query_value) {
        for value in value.split(',') {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let kind = value
                .parse::<u8>()
                .ok()
                .and_then(SegmentType::from_index)
                .or_else(|| SegmentType::parse(value));
            match kind {
                Some(kind) => wanted.push(kind),
                None => return Err(StatusCode::BAD_REQUEST.into_response()),
            }
        }
    }
    Ok(wanted)
}

fn segment_type_query_value(pair: &str) -> Option<&str> {
    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
    key.eq_ignore_ascii_case("includeSegmentTypes")
        .then_some(value)
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        warn!("unauthenticated jellyfin-compatible media segments request");
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
