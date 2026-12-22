use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::player::{PlayerLibrary, PlayerSearchResults, PlayerTitleCard, PlayerTitleKind};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::text_search::fold;
use volt_server_core::library::model::{
    DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT, LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT,
};

use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct SearchHintsQuery {
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<u32>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<u32>,
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "SearchTerm", alias = "searchTerm")]
    search_term: Option<String>,
    #[serde(default, alias = "IncludeItemTypes", alias = "includeItemTypes")]
    include_item_types: Option<String>,
    #[serde(default, alias = "ExcludeItemTypes", alias = "excludeItemTypes")]
    exclude_item_types: Option<String>,
    #[serde(default, alias = "MediaTypes", alias = "mediaTypes")]
    media_types: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "IsMovie", alias = "isMovie")]
    is_movie: Option<bool>,
    #[serde(default, alias = "IsSeries", alias = "isSeries")]
    is_series: Option<bool>,
    #[serde(default, alias = "IsNews", alias = "isNews")]
    is_news: Option<bool>,
    #[serde(default, alias = "IsKids", alias = "isKids")]
    is_kids: Option<bool>,
    #[serde(default, alias = "IsSports", alias = "isSports")]
    is_sports: Option<bool>,
    #[serde(default, alias = "IncludeMedia", alias = "includeMedia")]
    include_media: Option<bool>,
    #[serde(default, alias = "IncludeGenres", alias = "includeGenres")]
    include_genres: Option<bool>,
    #[serde(default, alias = "IncludeStudios", alias = "includeStudios")]
    include_studios: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SearchHintResultResponse {
    search_hints: Vec<SearchHintResponse>,
    total_record_count: u64,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SearchHintResponse {
    name: String,
    id: String,
    item_id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    matched_term: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_folder: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<u16>,
}

pub(crate) async fn search_hints_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<SearchHintsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    search_hints_response(&state, &actor, user_id, &query)
}

fn search_hints_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &SearchHintsQuery,
) -> Response {
    if actor.user_id() != Some(user_id) && !actor.is_system {
        return StatusCode::FORBIDDEN.into_response();
    }
    let search_term = match normalized_query_value(query.search_term.as_deref()) {
        Some(search_term) => search_term,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let requested_page = match browse_page(query) {
        Ok(page) => page,
        Err(response) => return response,
    };
    let parent_filter = match parent_filter(query) {
        Ok(parent_filter) => parent_filter,
        Err(response) => return response,
    };
    let allow_program_category_hints = program_category_filters_allow_hints(query);
    let mut search_hints = Vec::new();
    if allow_program_category_hints && media_hints_allowed(query) {
        let search_page = LibraryBrowsePage {
            limit: MAX_LIBRARY_BROWSE_PAGE_LIMIT,
            offset: 0,
        };
        let search = match state.app.player_search(actor, search_term, search_page) {
            Ok(search) => search,
            Err(error) => {
                warn!(%error, %user_id, "failed to run jellyfin-compatible search hints");
                return StatusCode::FORBIDDEN.into_response();
            }
        };
        search_hints.extend(media_search_hints(search, parent_filter, query));
    }
    if allow_program_category_hints
        && facet_hints_allowed("genre", query)
        && query.include_genres != Some(false)
    {
        match state.app.library_genres_for_parent(actor, parent_filter) {
            Ok(genres) => search_hints.extend(facet_search_hints(genres, search_term, "Genre")),
            Err(error) => {
                warn!(%error, %user_id, "failed to list genres for jellyfin-compatible search hints");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    }
    if allow_program_category_hints
        && facet_hints_allowed("studio", query)
        && query.include_studios != Some(false)
    {
        match state.app.library_studios_for_parent(actor, parent_filter) {
            Ok(studios) => search_hints.extend(facet_search_hints(studios, search_term, "Studio")),
            Err(error) => {
                warn!(%error, %user_id, "failed to list studios for jellyfin-compatible search hints");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    }

    let total_record_count = search_hints.len() as u64;
    let search_hints = page_search_hints(search_hints, &requested_page);
    (
        StatusCode::OK,
        Json(SearchHintResultResponse {
            search_hints,
            total_record_count,
        }),
    )
        .into_response()
}

fn media_search_hints(
    search: PlayerSearchResults,
    parent_filter: Option<LibraryId>,
    query: &SearchHintsQuery,
) -> Vec<SearchHintResponse> {
    let matched_term = search.query;
    let mut hints = Vec::new();
    for library_result in search.libraries {
        if parent_filter.is_some_and(|parent_id| parent_id != library_result.library.id) {
            continue;
        }
        hints.extend(
            library_result
                .items
                .into_iter()
                .filter(|card| title_allowed(card.kind, query))
                .map(|card| search_hint(&library_result.library, card, &matched_term)),
        );
    }
    hints
}

fn facet_search_hints(
    names: Vec<String>,
    search_term: &str,
    item_type: &'static str,
) -> Vec<SearchHintResponse> {
    names
        .into_iter()
        .filter(|name| name_matches_search(name, search_term))
        .map(|name| facet_search_hint(name, search_term, item_type))
        .collect()
}

fn facet_search_hint(
    name: String,
    matched_term: &str,
    item_type: &'static str,
) -> SearchHintResponse {
    SearchHintResponse {
        id: name.clone(),
        item_id: name.clone(),
        name,
        item_type,
        matched_term: matched_term.to_string(),
        media_type: None,
        is_folder: Some(true),
        production_year: None,
    }
}

fn page_search_hints(
    search_hints: Vec<SearchHintResponse>,
    page: &LibraryBrowsePage,
) -> Vec<SearchHintResponse> {
    let start = page.offset as usize;
    if start >= search_hints.len() {
        return Vec::new();
    }
    let end = start
        .saturating_add(page.limit as usize)
        .min(search_hints.len());
    search_hints
        .into_iter()
        .skip(start)
        .take(end - start)
        .collect()
}

fn search_hint(
    _library: &PlayerLibrary,
    card: PlayerTitleCard,
    matched_term: &str,
) -> SearchHintResponse {
    let id = title_id(&card.title_ref);
    let is_folder = matches!(card.kind, PlayerTitleKind::Series).then_some(true);
    let media_type = matches!(card.kind, PlayerTitleKind::Movie).then_some("Video");
    let production_year = card
        .subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.parse::<u16>().ok());

    SearchHintResponse {
        name: card.title,
        id: id.clone(),
        item_id: id,
        item_type: title_item_type(card.kind),
        matched_term: matched_term.to_string(),
        media_type,
        is_folder,
        production_year,
    }
}

fn title_id(title_ref: &str) -> String {
    title_ref
        .split_once(':')
        .map(|(_, id)| id.to_string())
        .unwrap_or_else(|| title_ref.to_string())
}

fn title_item_type(kind: PlayerTitleKind) -> &'static str {
    match kind {
        PlayerTitleKind::Movie => "Movie",
        PlayerTitleKind::Series => "Series",
    }
}

fn title_allowed(kind: PlayerTitleKind, query: &SearchHintsQuery) -> bool {
    if let Some(is_movie) = query.is_movie
        && matches!(kind, PlayerTitleKind::Movie) != is_movie
    {
        return false;
    }
    if let Some(is_series) = query.is_series
        && matches!(kind, PlayerTitleKind::Series) != is_series
    {
        return false;
    }
    let item_type = match kind {
        PlayerTitleKind::Movie => "movie",
        PlayerTitleKind::Series => "series",
    };
    if item_type_list(query.exclude_item_types.as_deref())
        .iter()
        .any(|excluded| excluded == item_type)
    {
        return false;
    }
    let include_types = item_type_list(query.include_item_types.as_deref());
    include_types.is_empty() || include_types.iter().any(|included| included == item_type)
}

fn media_hints_allowed(query: &SearchHintsQuery) -> bool {
    query.include_media != Some(false)
        && !media_types_exclude_video(query.media_types.as_deref())
        && (title_allowed(PlayerTitleKind::Movie, query)
            || title_allowed(PlayerTitleKind::Series, query))
}

fn program_category_filters_allow_hints(query: &SearchHintsQuery) -> bool {
    query.is_news != Some(true) && query.is_kids != Some(true) && query.is_sports != Some(true)
}

fn facet_hints_allowed(item_type: &str, query: &SearchHintsQuery) -> bool {
    if item_type_list(query.exclude_item_types.as_deref())
        .iter()
        .any(|excluded| excluded == item_type)
    {
        return false;
    }
    let include_types = item_type_list(query.include_item_types.as_deref());
    include_types.is_empty() || include_types.iter().any(|included| included == item_type)
}

fn media_types_exclude_video(value: Option<&str>) -> bool {
    let media_types = item_type_list(value);
    !media_types.is_empty() && !media_types.iter().any(|media_type| media_type == "video")
}

fn item_type_list(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

fn name_matches_search(name: &str, search_term: &str) -> bool {
    let name = fold(name);
    let terms = search_term
        .split_whitespace()
        .map(fold)
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    !terms.is_empty() && terms.iter().all(|term| name.contains(term))
}

fn browse_page(query: &SearchHintsQuery) -> std::result::Result<LibraryBrowsePage, Response> {
    let limit = query.limit.unwrap_or(DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT);
    LibraryBrowsePage::new(limit, query.start_index.unwrap_or(0))
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn parent_filter(query: &SearchHintsQuery) -> std::result::Result<Option<LibraryId>, Response> {
    normalized_query_value(query.parent_id.as_deref())
        .map(|parent_id| parent_id.parse::<LibraryId>())
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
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
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
