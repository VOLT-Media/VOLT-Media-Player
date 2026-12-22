use std::net::SocketAddr;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::player::PlayerHome;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{
    DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT, LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT,
};

use super::ItemsQuery;
use super::lookup::item_lookup;
use crate::schema::{ApiState, is_remote_request, request_actor};

pub(super) fn include_user_data(query: &ItemsQuery) -> bool {
    query.enable_user_data.unwrap_or(true)
}

pub(super) fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub(super) fn browse_page(query: &ItemsQuery) -> std::result::Result<LibraryBrowsePage, Response> {
    // Apps ask for any page size, or none at all to learn only the total.
    let limit = query
        .limit
        .unwrap_or(DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT)
        .clamp(1, MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    LibraryBrowsePage::new(limit, query.start_index.unwrap_or(0))
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

pub(super) fn parent_filter(
    query: &ItemsQuery,
) -> std::result::Result<Option<LibraryId>, Response> {
    normalized_query_value(query.parent_id.as_deref())
        .map(|parent_id| parent_id.parse::<LibraryId>())
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

pub(crate) fn ensure_item_visible(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
) -> std::result::Result<(), Response> {
    ensure_requested_user_visible(state, actor, user_id)?;
    item_lookup(state, actor, item_id).and_then(|lookup| {
        lookup
            .map(|_| ())
            .ok_or_else(|| StatusCode::NOT_FOUND.into_response())
    })
}

pub(super) fn installation_id(
    state: &ApiState,
    context: &str,
) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, context, "failed to resolve installation id for jellyfin-compatible items");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

pub(super) fn requested_user_id(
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

pub(super) fn player_home_for_request(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    context: &'static str,
) -> std::result::Result<PlayerHome, Response> {
    if !actor.is_system && actor.user_id() != Some(user_id) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    state.app.player_home(actor).map_err(|error| {
        warn!(%error, %user_id, context, "failed to load jellyfin-compatible player home");
        StatusCode::FORBIDDEN.into_response()
    })
}

pub(super) fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<(), Response> {
    if actor.is_system || actor.user.as_ref().is_some_and(|user| user.id == user_id) {
        return Ok(());
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible items");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

pub(super) fn authenticated_actor(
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

pub(super) fn elevated_actor(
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
