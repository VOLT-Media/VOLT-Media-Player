use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::{CollectionId, UserId};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::collections::model::CreateCollectionInput;

use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct CreateCollectionQuery {
    #[serde(default, alias = "Name", alias = "name")]
    name: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "IsLocked", alias = "isLocked")]
    is_locked: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct CollectionCreationResponse {
    id: String,
}

pub(crate) async fn create_collection_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<CreateCollectionQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let owner_user_id = match actor_user_id(&actor) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let collection = match state.app.create_collection(
        &actor,
        CreateCollectionInput {
            name: query.name,
            owner_user_id,
            parent_id: query.parent_id,
            is_locked: query.is_locked.unwrap_or(false),
            item_ids: collection_item_ids(raw_query.as_deref()),
        },
    ) {
        Ok(collection) => collection,
        Err(error) => return collection_error(error, "create collection"),
    };

    (
        StatusCode::OK,
        Json(CollectionCreationResponse {
            id: collection.id.to_string(),
        }),
    )
        .into_response()
}

pub(crate) async fn add_collection_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(collection_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let collection_id = match parse_collection_id(&collection_id) {
        Ok(collection_id) => collection_id,
        Err(response) => return response,
    };
    let item_ids = collection_item_ids(raw_query.as_deref());
    if item_ids.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state
        .app
        .add_collection_items(&actor, collection_id, item_ids)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => collection_error(error, "add collection items"),
    }
}

pub(crate) async fn remove_collection_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(collection_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let collection_id = match parse_collection_id(&collection_id) {
        Ok(collection_id) => collection_id,
        Err(response) => return response,
    };
    let item_ids = collection_item_ids(raw_query.as_deref());
    if item_ids.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state
        .app
        .remove_collection_items(&actor, collection_id, item_ids)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => collection_error(error, "remove collection items"),
    }
}

fn collection_item_ids(raw_query: Option<&str>) -> Vec<String> {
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

fn parse_collection_id(value: &str) -> std::result::Result<CollectionId, Response> {
    value
        .parse::<CollectionId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn actor_user_id(actor: &ActorContext) -> std::result::Result<UserId, Response> {
    actor
        .user_id()
        .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn collection_error(error: anyhow::Error, context: &'static str) -> Response {
    let message = error.to_string();
    if message == "collection not found" || message == "title not found" {
        return StatusCode::NOT_FOUND.into_response();
    }
    if message == "forbidden" {
        return StatusCode::FORBIDDEN.into_response();
    }
    if message.contains("authentication required")
        || message.contains("authenticated user required")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    warn!(%error, context, "jellyfin-compatible collection operation failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}
