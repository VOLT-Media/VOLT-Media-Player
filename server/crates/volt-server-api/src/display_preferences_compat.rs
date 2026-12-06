use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use md5::{Digest, Md5};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use tracing::warn;
use uuid::Uuid;
use volt_model::identity::ids::UserId;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::personalization::model::DisplayPreferences;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DisplayPreferencesQuery {
    user_id: Option<String>,
    client: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct DisplayPreferencesResponse {
    id: String,
    view_type: Option<String>,
    sort_by: String,
    index_by: Option<String>,
    remember_indexing: bool,
    primary_image_height: u32,
    primary_image_width: u32,
    custom_prefs: BTreeMap<String, String>,
    scroll_direction: String,
    show_backdrop: bool,
    remember_sorting: bool,
    sort_order: String,
    show_sidebar: bool,
    client: String,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct DisplayPreferencesRequest {
    #[serde(alias = "viewType")]
    view_type: Option<String>,
    #[serde(alias = "sortBy")]
    sort_by: Option<String>,
    #[serde(alias = "indexBy")]
    index_by: Option<String>,
    #[serde(alias = "rememberIndexing")]
    remember_indexing: Option<bool>,
    #[serde(alias = "primaryImageHeight")]
    primary_image_height: Option<u32>,
    #[serde(alias = "primaryImageWidth")]
    primary_image_width: Option<u32>,
    #[serde(default, alias = "customPrefs")]
    custom_prefs: BTreeMap<String, String>,
    #[serde(alias = "scrollDirection")]
    scroll_direction: Option<String>,
    #[serde(alias = "showBackdrop")]
    show_backdrop: Option<bool>,
    #[serde(alias = "rememberSorting")]
    remember_sorting: Option<bool>,
    #[serde(alias = "sortOrder")]
    sort_order: Option<String>,
    #[serde(alias = "showSidebar")]
    show_sidebar: Option<bool>,
}

pub(crate) async fn display_preferences_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(display_preferences_id): AxumPath<String>,
    Query(query): Query<DisplayPreferencesQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, user_id) {
        return response;
    }
    let client = match normalized_query_value(query.client.as_deref()) {
        Some(client) => client,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };

    let preferences = match state.app.display_preferences(
        &actor,
        user_id,
        &display_preferences_id,
        client,
    ) {
        Ok(preferences) => preferences,
        Err(error) => {
            warn!(%error, %user_id, %display_preferences_id, %client, "failed to load jellyfin-compatible display preferences");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    (
        StatusCode::OK,
        Json(display_preferences_response(preferences)),
    )
        .into_response()
}

pub(crate) async fn display_preferences_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(display_preferences_id): AxumPath<String>,
    Query(query): Query<DisplayPreferencesQuery>,
    Json(request): Json<DisplayPreferencesRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, user_id) {
        return response;
    }
    let client = match normalized_query_value(query.client.as_deref()) {
        Some(client) => client,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let existing = match state.app.display_preferences(
        &actor,
        user_id,
        &display_preferences_id,
        client,
    ) {
        Ok(preferences) => preferences,
        Err(error) => {
            warn!(%error, %user_id, %display_preferences_id, %client, "failed to load jellyfin-compatible display preferences for update");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let updated = merge_display_preferences(existing, request);

    match state.app.save_display_preferences(&actor, user_id, updated) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, %user_id, %display_preferences_id, %client, "failed to save jellyfin-compatible display preferences");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn display_preferences_response(preferences: DisplayPreferences) -> DisplayPreferencesResponse {
    DisplayPreferencesResponse {
        id: jellyfin_display_preferences_id(&preferences.display_preferences_id),
        view_type: preferences.view_type,
        sort_by: preferences.sort_by,
        index_by: preferences.index_by,
        remember_indexing: preferences.remember_indexing,
        primary_image_height: preferences.primary_image_height,
        primary_image_width: preferences.primary_image_width,
        custom_prefs: preferences.custom_prefs,
        scroll_direction: preferences.scroll_direction,
        show_backdrop: preferences.show_backdrop,
        remember_sorting: preferences.remember_sorting,
        sort_order: preferences.sort_order,
        show_sidebar: preferences.show_sidebar,
        client: preferences.client,
    }
}

fn jellyfin_display_preferences_id(display_preferences_id: &str) -> String {
    Uuid::parse_str(display_preferences_id)
        .unwrap_or_else(|_| jellyfin_md5_guid(display_preferences_id))
        .to_string()
}

fn jellyfin_md5_guid(value: &str) -> Uuid {
    let mut bytes = Vec::with_capacity(value.len() * 2);
    for unit in value.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let digest = Md5::digest(bytes);
    let mut guid_bytes = [0_u8; 16];
    guid_bytes.copy_from_slice(&digest);
    Uuid::from_bytes_le(guid_bytes)
}

fn merge_display_preferences(
    mut preferences: DisplayPreferences,
    request: DisplayPreferencesRequest,
) -> DisplayPreferences {
    if let Some(view_type) = request.view_type {
        preferences.view_type = normalized_owned(view_type);
    }
    if let Some(sort_by) = request.sort_by.and_then(normalized_owned) {
        preferences.sort_by = sort_by;
    }
    if let Some(index_by) = request.index_by {
        preferences.index_by = normalized_owned(index_by);
    }
    if let Some(remember_indexing) = request.remember_indexing {
        preferences.remember_indexing = remember_indexing;
    }
    if let Some(primary_image_height) = request.primary_image_height {
        preferences.primary_image_height = primary_image_height;
    }
    if let Some(primary_image_width) = request.primary_image_width {
        preferences.primary_image_width = primary_image_width;
    }
    for (key, value) in request.custom_prefs {
        preferences.custom_prefs.insert(key, value);
    }
    if let Some(scroll_direction) = request.scroll_direction.and_then(normalized_owned) {
        preferences.scroll_direction = scroll_direction;
    }
    if let Some(show_backdrop) = request.show_backdrop {
        preferences.show_backdrop = show_backdrop;
    }
    if let Some(remember_sorting) = request.remember_sorting {
        preferences.remember_sorting = remember_sorting;
    }
    if let Some(sort_order) = request.sort_order.and_then(normalized_owned) {
        preferences.sort_order = sort_order;
    }
    if let Some(show_sidebar) = request.show_sidebar {
        preferences.show_sidebar = show_sidebar;
    }
    preferences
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

fn ensure_requested_user_visible(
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
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible display preferences");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalized_owned(value: String) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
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
