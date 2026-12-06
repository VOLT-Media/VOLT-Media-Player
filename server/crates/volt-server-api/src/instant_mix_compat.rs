use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::Value;
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{PlaylistId, UserId};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct InstantMixQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "Id", alias = "id")]
    id: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct InstantMixResponse {
    items: Vec<Value>,
    total_record_count: u64,
    start_index: u32,
}

pub(crate) async fn item_instant_mix_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<InstantMixQuery>,
) -> Response {
    instant_mix_for_item_id(&state, &headers, peer_addr, item_id.as_str(), &query)
}

pub(crate) async fn query_item_instant_mix_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<InstantMixQuery>,
) -> Response {
    let Some(item_id) = normalized_query_value(query.id.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    instant_mix_for_item_id(&state, &headers, peer_addr, item_id, &query)
}

pub(crate) async fn playlist_instant_mix_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match playlist_id.parse::<PlaylistId>() {
        Ok(playlist_id) => playlist_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match state.app.playlist(&actor, playlist_id) {
        Ok(Some(_)) => empty_instant_mix_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(
                %error,
                %playlist_id,
                "failed to load playlist for jellyfin-compatible instant mix"
            );
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub(crate) async fn music_genre_instant_mix_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_name): AxumPath<String>,
) -> Response {
    match authenticated_actor(&state, &headers, peer_addr) {
        Ok(_) => empty_instant_mix_response(),
        Err(response) => response,
    }
}

fn instant_mix_for_item_id(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    item_id: &str,
    query: &InstantMixQuery,
) -> Response {
    let actor = match authenticated_actor(state, headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = crate::items_compat::ensure_item_visible(state, &actor, user_id, item_id)
    {
        return response;
    }
    empty_instant_mix_response()
}

fn empty_instant_mix_response() -> Response {
    (
        StatusCode::OK,
        Json(InstantMixResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index: 0,
        }),
    )
        .into_response()
}

fn requested_user_id(
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match normalized_query_value(requested_user_id) {
        Some(user_id) => user_id
            .parse::<UserId>()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response()),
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

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}
