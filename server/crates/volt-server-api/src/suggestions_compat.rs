use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_model::identity::ids::UserId;
use volt_model::player::{PlayerLibrary, PlayerTitleCard, PlayerTitleKind, PlayerUserItemData};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::images_compat::poster_tags;
use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SuggestionsQuery {
    #[serde(default, alias = "userId", alias = "UserId")]
    user_id: Option<String>,
    #[serde(default, alias = "mediaType", alias = "MediaType")]
    media_type: Option<String>,
    #[serde(default, alias = "Type", rename = "type")]
    item_type: Option<String>,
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
    items: Vec<BaseItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct BaseItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    parent_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    sort_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<u16>,
    premiere_date: Option<&'static str>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
    user_data: UserDataResponse,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserDataResponse {
    playback_position_ticks: u64,
    play_count: u32,
    is_favorite: bool,
    played: bool,
}

pub(crate) async fn suggestions_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<SuggestionsQuery>,
) -> Response {
    suggestions_response(state, headers, peer_addr, query, None)
}

pub(crate) async fn legacy_suggestions_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    Query(query): Query<SuggestionsQuery>,
) -> Response {
    suggestions_response(state, headers, peer_addr, query, Some(user_id))
}

fn suggestions_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    query: SuggestionsQuery,
    route_user_id: Option<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let requested_user_id = route_user_id.as_deref().or(query.user_id.as_deref());
    if let Err(response) = ensure_requested_user_visible(&state, &actor, requested_user_id) {
        return response;
    }
    let start_index = match non_negative_u32(query.start_index) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let limit = match optional_positive_u32(query.limit) {
        Ok(limit) => limit,
        Err(response) => return response,
    };
    let mut items = match suggestion_items(&state, &actor, &query) {
        Ok(items) => items,
        Err(response) => return response,
    };
    let total_record_count = if query.enable_total_record_count {
        items.len() as u64
    } else {
        0
    };
    items = page_items(items, start_index, limit);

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

fn suggestion_items(
    state: &ApiState,
    actor: &ActorContext,
    query: &SuggestionsQuery,
) -> std::result::Result<Vec<BaseItemResponse>, Response> {
    let server_id = installation_id(state, "suggestions")?;
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible suggestions");
        StatusCode::FORBIDDEN.into_response()
    })?;

    let mut items = Vec::new();
    for library in libraries {
        let cards = all_title_cards_for_library(state, actor, &library)?;
        items.extend(
            cards
                .into_iter()
                .filter(|card| title_allowed(card.kind, query))
                .map(|card| title_item(card, library.id.to_string(), &server_id)),
        );
    }
    items.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then(left.parent_id.cmp(&right.parent_id))
            .then(left.id.cmp(&right.id))
    });
    Ok(items)
}

fn all_title_cards_for_library(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
) -> std::result::Result<Vec<PlayerTitleCard>, Response> {
    let mut items = Vec::new();
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build internal jellyfin-compatible suggestions page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = state
            .app
            .player_library(actor, &library.slug, page)
            .map_err(|error| {
                warn!(
                    %error,
                    library_id = %library.id,
                    "failed to list library titles for jellyfin-compatible suggestions"
                );
                StatusCode::FORBIDDEN.into_response()
            })?;
        let Some(page_result) = page_result else {
            return Ok(items);
        };
        let count = page_result.items.len() as u32;
        items.extend(page_result.items);
        if count < MAX_LIBRARY_BROWSE_PAGE_LIMIT {
            return Ok(items);
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }
}

fn title_item(card: PlayerTitleCard, parent_id: String, server_id: &str) -> BaseItemResponse {
    let item_type = title_item_type(card.kind);
    let is_folder = matches!(card.kind, PlayerTitleKind::Series);
    let media_type = matches!(card.kind, PlayerTitleKind::Movie).then_some("Video");
    let id = title_id(&card.title_ref);
    let production_year = card
        .subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.parse::<u16>().ok());

    BaseItemResponse {
        name: card.title.clone(),
        server_id: server_id.to_string(),
        id,
        item_type,
        is_folder,
        parent_id,
        media_type,
        overview: card.summary,
        sort_name: card.title,
        production_year,
        premiere_date: None,
        image_tags: poster_tags(card.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltRef", card.title_ref.as_str()),
            ("VoltTitleSlug", card.title_slug.as_str()),
        ]),
        user_data: card
            .user_data
            .map(user_data_response)
            .unwrap_or_else(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn title_allowed(kind: PlayerTitleKind, query: &SuggestionsQuery) -> bool {
    let item_type = match kind {
        PlayerTitleKind::Movie => "movie",
        PlayerTitleKind::Series => "series",
    };
    let include_types = normalized_list(query.item_type.as_deref());
    if !include_types.is_empty() && !include_types.iter().any(|included| included == item_type) {
        return false;
    }

    let media_type = match kind {
        PlayerTitleKind::Movie => Some("video"),
        PlayerTitleKind::Series => None,
    };
    let media_types = normalized_list(query.media_type.as_deref());
    media_types.is_empty()
        || media_type.is_some_and(|media_type| media_types.iter().any(|value| value == media_type))
}

fn page_items(
    items: Vec<BaseItemResponse>,
    start_index: u32,
    limit: Option<u32>,
) -> Vec<BaseItemResponse> {
    items
        .into_iter()
        .skip(start_index as usize)
        .take(limit.map_or(usize::MAX, |limit| limit as usize))
        .collect()
}

fn provider_ids<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn user_data_response(data: PlayerUserItemData) -> UserDataResponse {
    UserDataResponse {
        playback_position_ticks: 0,
        play_count: data.play_count,
        is_favorite: data.is_favorite,
        played: data.played,
    }
}

fn default_user_data() -> UserDataResponse {
    UserDataResponse {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: false,
    }
}

fn title_item_type(kind: PlayerTitleKind) -> &'static str {
    match kind {
        PlayerTitleKind::Movie => "Movie",
        PlayerTitleKind::Series => "Series",
    }
}

fn title_id(title_ref: &str) -> String {
    title_ref
        .rsplit_once(':')
        .map(|(_, id)| id)
        .unwrap_or(title_ref)
        .to_string()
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
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible suggestions");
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

fn optional_positive_u32(value: Option<i64>) -> std::result::Result<Option<u32>, Response> {
    match value {
        Some(value) if value <= 0 => Err(StatusCode::BAD_REQUEST.into_response()),
        Some(value) => u32::try_from(value)
            .map(Some)
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => Ok(None),
    }
}

fn normalized_list(value: Option<&str>) -> Vec<String> {
    normalized_query_value(value)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default()
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn installation_id(state: &ApiState, context: &str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, context, "failed to load installation id");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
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
