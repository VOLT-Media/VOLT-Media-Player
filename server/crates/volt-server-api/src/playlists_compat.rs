use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use tracing::warn;
use volt_model::identity::ids::{MovieId, PlaylistId, PlaylistItemId, SeriesId, UserId};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::playlists::model::{
    CreatePlaylistInput, Playlist, PlaylistItem, PlaylistShare, PlaylistShareInput,
    UpdatePlaylistInput,
};

use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct CreatePlaylistQuery {
    #[serde(default, alias = "Name", alias = "name")]
    name: Option<String>,
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "MediaType", alias = "mediaType")]
    media_type: Option<String>,
    #[serde(default, alias = "IsPublic", alias = "isPublic")]
    is_public: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct CreatePlaylistRequest {
    #[serde(alias = "Name")]
    name: Option<String>,
    #[serde(alias = "Ids")]
    ids: Vec<String>,
    #[serde(alias = "UserId")]
    user_id: Option<String>,
    #[serde(alias = "MediaType")]
    media_type: Option<String>,
    #[serde(alias = "Users")]
    users: Vec<PlaylistUserPermissionsRequest>,
    #[serde(alias = "IsPublic")]
    is_public: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct UpdatePlaylistRequest {
    #[serde(alias = "Name")]
    name: Option<String>,
    #[serde(alias = "Ids")]
    ids: Option<Vec<String>>,
    #[serde(alias = "Users")]
    users: Option<Vec<PlaylistUserPermissionsRequest>>,
    #[serde(alias = "IsPublic")]
    is_public: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct UpdatePlaylistUserRequest {
    #[serde(alias = "CanEdit")]
    can_edit: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct PlaylistItemsQuery {
    #[serde(default, alias = "Position", alias = "position")]
    position: Option<u32>,
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<u32>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<u32>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaylistUserPermissionsRequest {
    #[serde(alias = "UserId")]
    user_id: String,
    #[serde(default, alias = "CanEdit")]
    can_edit: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistCreationResponse {
    id: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistResponse {
    shares: Vec<PlaylistUserPermissionsResponse>,
    open_access: bool,
    item_ids: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistUserPermissionsResponse {
    user_id: String,
    can_edit: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<PlaylistItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    media_type: Option<&'static str>,
    sort_name: String,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
    playlist_item_id: String,
}

pub(crate) async fn create_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<CreatePlaylistQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let (body, _body_provided) =
        match optional_json_body::<CreatePlaylistRequest>(&body, "create playlist") {
            Ok(body) => body,
            Err(response) => return response,
        };
    let owner_user_id =
        match requested_user_id(&actor, query.user_id.as_deref().or(body.user_id.as_deref())) {
            Ok(user_id) => user_id,
            Err(response) => return response,
        };
    let shares = match share_inputs(body.users) {
        Ok(shares) => shares,
        Err(response) => return response,
    };
    let query_item_ids = query_values(raw_query.as_deref(), "ids");
    let item_ids = if query_item_ids.is_empty() {
        body.ids
    } else {
        query_item_ids
    };
    let input = CreatePlaylistInput {
        name: query.name.or(body.name),
        owner_user_id,
        media_type: query.media_type.or(body.media_type),
        // Playlists are private unless the caller explicitly asks to share them.
        open_access: query.is_public.or(body.is_public).unwrap_or(false),
        item_ids,
        shares,
    };
    let playlist = match state.app.create_playlist(&actor, input) {
        Ok(playlist) => playlist,
        Err(error) => return playlist_error(error, "create playlist"),
    };

    (
        StatusCode::OK,
        Json(PlaylistCreationResponse {
            id: playlist.id.to_string(),
        }),
    )
        .into_response()
}

pub(crate) async fn update_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request = match update_playlist_request_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let shares = match request.users.map(share_inputs).transpose() {
        Ok(shares) => shares,
        Err(response) => return response,
    };
    let input = UpdatePlaylistInput {
        name: request.name,
        item_ids: request.ids,
        open_access: request.is_public,
        shares,
    };
    match state.app.update_playlist(&actor, playlist_id, input) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "update playlist"),
    }
}

fn optional_json_body<T>(
    body: &[u8],
    label: &'static str,
) -> std::result::Result<(T, bool), Response>
where
    T: Default + DeserializeOwned,
{
    if body.is_empty() {
        return Ok((T::default(), false));
    }

    serde_json::from_slice(body)
        .map(|request| (request, true))
        .map_err(|error| {
            warn!(%error, label, "failed to parse jellyfin-compatible playlist body");
            StatusCode::BAD_REQUEST.into_response()
        })
}

fn update_playlist_request_body(
    body: &[u8],
) -> std::result::Result<UpdatePlaylistRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

pub(crate) async fn playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let playlist = match state.app.playlist(&actor, playlist_id) {
        Ok(Some(playlist)) => playlist,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return playlist_error(error, "get playlist"),
    };

    (StatusCode::OK, Json(playlist_response(&playlist))).into_response()
}

pub(crate) async fn playlist_users_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    match state.app.playlist_users(&actor, playlist_id) {
        Ok(users) => (
            StatusCode::OK,
            Json(users.into_iter().map(share_response).collect::<Vec<_>>()),
        )
            .into_response(),
        Err(error) => playlist_error(error, "get playlist users"),
    }
}

pub(crate) async fn playlist_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((playlist_id, user_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let user_id = match parse_user_id(&user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    match state.app.playlist_user(&actor, playlist_id, user_id) {
        Ok(Some(user)) => (StatusCode::OK, Json(share_response(user))).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => playlist_error(error, "get playlist user"),
    }
}

pub(crate) async fn update_playlist_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((playlist_id, user_id)): AxumPath<(String, String)>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let user_id = match parse_user_id(&user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let (request, _) =
        match optional_json_body::<UpdatePlaylistUserRequest>(&body, "update playlist user") {
            Ok(request) => request,
            Err(response) => return response,
        };
    let can_edit = request.can_edit.unwrap_or(false);
    match state
        .app
        .update_playlist_user(&actor, playlist_id, user_id, can_edit)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "update playlist user"),
    }
}

pub(crate) async fn remove_playlist_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((playlist_id, user_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let user_id = match parse_user_id(&user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    match state.app.remove_playlist_user(&actor, playlist_id, user_id) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "remove playlist user"),
    }
}

pub(crate) async fn add_playlist_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<PlaylistItemsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let item_ids = query_values(raw_query.as_deref(), "ids");
    if item_ids.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let user_id = match optional_user_id(query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    match state
        .app
        .add_playlist_items(&actor, playlist_id, item_ids, query.position, user_id)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "add playlist items"),
    }
}

pub(crate) async fn move_playlist_item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((playlist_id, item_id, new_index)): AxumPath<(String, String, u32)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let playlist_item_id = match item_id.parse::<PlaylistItemId>() {
        Ok(item_id) => item_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match state
        .app
        .move_playlist_item(&actor, playlist_id, playlist_item_id, new_index)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "move playlist item"),
    }
}

pub(crate) async fn remove_playlist_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let entry_ids = query_values(raw_query.as_deref(), "entryIds");
    if entry_ids.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state
        .app
        .remove_playlist_items(&actor, playlist_id, entry_ids)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => playlist_error(error, "remove playlist items"),
    }
}

pub(crate) async fn playlist_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(playlist_id): AxumPath<String>,
    Query(query): Query<PlaylistItemsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playlist_id = match parse_playlist_id(&playlist_id) {
        Ok(playlist_id) => playlist_id,
        Err(response) => return response,
    };
    let playlist = match state.app.playlist(&actor, playlist_id) {
        Ok(Some(playlist)) => playlist,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return playlist_error(error, "get playlist items"),
    };
    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to load server id for playlist items");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let start_index = query.start_index.unwrap_or(0);
    let total_record_count = playlist.items.len() as u64;
    let items = page_items(&playlist.items, start_index, query.limit)
        .into_iter()
        .map(|item| playlist_item_response(&state, &actor, item, &server_id))
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

fn playlist_response(playlist: &Playlist) -> PlaylistResponse {
    PlaylistResponse {
        shares: playlist
            .shares
            .iter()
            .cloned()
            .map(share_response)
            .collect(),
        open_access: playlist.open_access,
        item_ids: playlist
            .items
            .iter()
            .map(|item| item.item_id.clone())
            .collect(),
    }
}

fn share_response(share: PlaylistShare) -> PlaylistUserPermissionsResponse {
    PlaylistUserPermissionsResponse {
        user_id: share.user_id.to_string(),
        can_edit: share.can_edit,
    }
}

fn playlist_item_response(
    state: &ApiState,
    actor: &ActorContext,
    item: PlaylistItem,
    server_id: &str,
) -> PlaylistItemResponse {
    let summary = item_summary(state, actor, &item.item_id).unwrap_or_else(|| ItemSummary {
        name: item.item_id.clone(),
        item_type: "Movie",
        is_folder: false,
        media_type: Some("Video"),
        provider_ids: BTreeMap::new(),
    });
    PlaylistItemResponse {
        name: summary.name.clone(),
        server_id: server_id.to_string(),
        id: item.item_id,
        item_type: summary.item_type,
        is_folder: summary.is_folder,
        media_type: summary.media_type,
        sort_name: summary.name,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: summary.provider_ids,
        playlist_item_id: item.id.to_string(),
    }
}

struct ItemSummary {
    name: String,
    item_type: &'static str,
    is_folder: bool,
    media_type: Option<&'static str>,
    provider_ids: BTreeMap<String, String>,
}

fn item_summary(state: &ApiState, actor: &ActorContext, item_id: &str) -> Option<ItemSummary> {
    if let Ok(movie_id) = item_id.parse::<MovieId>()
        && let Ok(Some(movie)) = state.app.movie(actor, movie_id)
    {
        return Some(ItemSummary {
            name: movie.title,
            item_type: "Movie",
            is_folder: false,
            media_type: Some("Video"),
            provider_ids: provider_ids([("VoltItemKind", "Movie")]),
        });
    }
    if let Ok(series_id) = item_id.parse::<SeriesId>()
        && let Ok(Some(series)) = state.app.series_detail(actor, series_id)
    {
        return Some(ItemSummary {
            name: series.title,
            item_type: "Series",
            is_folder: true,
            media_type: None,
            provider_ids: provider_ids([("VoltItemKind", "Series")]),
        });
    }
    None
}

fn provider_ids<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn page_items(items: &[PlaylistItem], start_index: u32, limit: Option<u32>) -> Vec<PlaylistItem> {
    let start = start_index as usize;
    if start >= items.len() {
        return Vec::new();
    }
    let limit = limit.unwrap_or(items.len() as u32) as usize;
    items.iter().skip(start).take(limit).cloned().collect()
}

fn share_inputs(
    users: Vec<PlaylistUserPermissionsRequest>,
) -> std::result::Result<Vec<PlaylistShareInput>, Response> {
    users
        .into_iter()
        .map(|user| {
            Ok(PlaylistShareInput {
                user_id: parse_user_id(&user.user_id)?,
                can_edit: user.can_edit,
            })
        })
        .collect()
}

fn query_values(raw_query: Option<&str>, expected_key: &str) -> Vec<String> {
    let Some(raw_query) = raw_query else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case(expected_key) {
            continue;
        }
        values.extend(comma_values(&value));
    }
    values
}

fn comma_values(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn requested_user_id(
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match requested_user_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(user_id) => parse_user_id(user_id),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response()),
    }
}

fn optional_user_id(value: Option<&str>) -> std::result::Result<Option<UserId>, Response> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(parse_user_id)
        .transpose()
}

fn parse_playlist_id(value: &str) -> std::result::Result<PlaylistId, Response> {
    value
        .parse::<PlaylistId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn parse_user_id(value: &str) -> std::result::Result<UserId, Response> {
    value
        .parse::<UserId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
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

fn playlist_error(error: anyhow::Error, context: &'static str) -> Response {
    let message = error.to_string();
    if message == "playlist not found" || message == "title not found" {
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
    warn!(%error, context, "jellyfin-compatible playlist operation failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}
