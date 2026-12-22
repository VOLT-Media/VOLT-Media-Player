use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::text_search::fold;

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ItemFacetsQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<u32>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<u32>,
    #[serde(default, alias = "SearchTerm", alias = "searchTerm")]
    search_term: Option<String>,
    #[serde(
        default,
        alias = "NameStartsWithOrGreater",
        alias = "nameStartsWithOrGreater"
    )]
    name_starts_with_or_greater: Option<String>,
    #[serde(default, alias = "NameStartsWith", alias = "nameStartsWith")]
    name_starts_with: Option<String>,
    #[serde(default, alias = "NameLessThan", alias = "nameLessThan")]
    name_less_than: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "SortOrder", alias = "sortOrder")]
    sort_order: Option<String>,
    #[serde(
        default,
        alias = "EnableTotalRecordCount",
        alias = "enableTotalRecordCount"
    )]
    enable_total_record_count: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<FacetItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct FacetItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    sort_name: String,
    premiere_date: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<u64>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

pub(crate) async fn item_facets_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    uri: Uri,
    Query(query): Query<ItemFacetsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }

    let mut items = match facet_kind(uri.path()) {
        FacetKind::Genre => match genre_items(&state, &actor, &query, "Genre") {
            Ok(items) => items,
            Err(response) => return response,
        },
        FacetKind::MusicGenre => match genre_items(&state, &actor, &query, "MusicGenre") {
            Ok(items) => items,
            Err(response) => return response,
        },
        FacetKind::Studio => match studio_items(&state, &actor, &query) {
            Ok(items) => items,
            Err(response) => return response,
        },
        FacetKind::Unsupported => Vec::new(),
    };
    if is_descending(query.sort_order.as_deref()) {
        items.reverse();
    }
    let total_record_count = if query.enable_total_record_count.unwrap_or(true) {
        items.len() as u64
    } else {
        0
    };
    let start_index = query.start_index.unwrap_or_default();
    let items = page_items(items, start_index, query.limit);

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

pub(crate) async fn item_facet_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    uri: Uri,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<ItemFacetsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }

    match facet_kind(uri.path()) {
        FacetKind::Genre => genre_item_response(&state, &actor, name.as_str(), "Genre", true),
        FacetKind::MusicGenre => {
            genre_item_response(&state, &actor, name.as_str(), "MusicGenre", false)
        }
        FacetKind::Studio => studio_item_response(&state, &actor, name.as_str()),
        FacetKind::Unsupported => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum FacetKind {
    Genre,
    MusicGenre,
    Studio,
    Unsupported,
}

fn facet_kind(path: &str) -> FacetKind {
    if path == "/Genres" || path.starts_with("/Genres/") {
        FacetKind::Genre
    } else if path == "/MusicGenres" || path.starts_with("/MusicGenres/") {
        FacetKind::MusicGenre
    } else if path == "/Studios" || path.starts_with("/Studios/") {
        FacetKind::Studio
    } else {
        FacetKind::Unsupported
    }
}

fn genre_items(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemFacetsQuery,
    item_type: &'static str,
) -> std::result::Result<Vec<FacetItemResponse>, Response> {
    let server_id = installation_id(state, "genre facets")?;
    let filters = FacetNameFilters::from_query(query);
    let parent_id = query_parent_id(query)?;
    let genres = library_genres(state, actor, parent_id)?;
    Ok(genres
        .into_iter()
        .filter(|genre| filters.matches(genre))
        .map(|genre| facet_item(genre, &server_id, item_type))
        .collect())
}

fn genre_item_response(
    state: &ApiState,
    actor: &ActorContext,
    name: &str,
    item_type: &'static str,
    allow_missing: bool,
) -> Response {
    let genres = match library_genres(state, actor, None) {
        Ok(genres) => genres,
        Err(response) => return response,
    };
    let genre = match matching_jellyfin_genre_name(genres, name) {
        Some(genre) => genre,
        None if allow_missing => name.to_string(),
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let server_id = match installation_id(state, "genre facet") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(facet_item(genre, &server_id, item_type)),
    )
        .into_response()
}

fn matching_jellyfin_genre_name(genres: Vec<String>, name: &str) -> Option<String> {
    if let Some(genre) = matching_name(&genres, name) {
        return Some(genre.clone());
    }
    if !name.contains('-') {
        return None;
    }
    ['&', '/', '?']
        .into_iter()
        .find_map(|replacement| matching_name(&genres, &slug_variant(name, replacement)).cloned())
}

fn matching_name<'a>(names: &'a [String], expected: &str) -> Option<&'a String> {
    names
        .iter()
        .find(|name| name.eq_ignore_ascii_case(expected))
}

fn slug_variant(name: &str, replacement: char) -> String {
    name.chars()
        .map(|ch| if ch == '-' { replacement } else { ch })
        .collect()
}

fn studio_items(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemFacetsQuery,
) -> std::result::Result<Vec<FacetItemResponse>, Response> {
    let server_id = installation_id(state, "studio facets")?;
    let filters = FacetNameFilters::from_query(query);
    let parent_id = query_parent_id(query)?;
    let studios = library_studios(state, actor, parent_id)?;
    Ok(studios
        .into_iter()
        .filter(|studio| filters.matches(studio))
        .map(|studio| facet_item(studio, &server_id, "Studio"))
        .collect())
}

fn studio_item_response(state: &ApiState, actor: &ActorContext, name: &str) -> Response {
    let studios = match library_studios(state, actor, None) {
        Ok(studios) => studios,
        Err(response) => return response,
    };
    let Some(studio) = studios
        .into_iter()
        .find(|studio| studio.eq_ignore_ascii_case(name))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let server_id = match installation_id(state, "studio facet") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(facet_item(studio, &server_id, "Studio")),
    )
        .into_response()
}

fn library_studios(
    state: &ApiState,
    actor: &ActorContext,
    parent_id: Option<LibraryId>,
) -> std::result::Result<Vec<String>, Response> {
    state
        .app
        .library_studios_for_parent(actor, parent_id)
        .map_err(|error| {
            warn!(%error, "failed to load jellyfin-compatible studios");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn library_genres(
    state: &ApiState,
    actor: &ActorContext,
    parent_id: Option<LibraryId>,
) -> std::result::Result<Vec<String>, Response> {
    state
        .app
        .library_genres_for_parent(actor, parent_id)
        .map_err(|error| {
            warn!(%error, "failed to load jellyfin-compatible genres");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn query_parent_id(query: &ItemFacetsQuery) -> std::result::Result<Option<LibraryId>, Response> {
    normalized_query_value(query.parent_id.as_deref())
        .map(str::parse::<LibraryId>)
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

#[derive(Debug, Default)]
struct FacetNameFilters {
    search_term: Option<String>,
    name_starts_with_or_greater: Option<String>,
    name_starts_with: Option<String>,
    name_less_than: Option<String>,
}

impl FacetNameFilters {
    fn from_query(query: &ItemFacetsQuery) -> Self {
        Self {
            search_term: normalized_lowercase(query.search_term.as_deref()).map(|term| fold(&term)),
            name_starts_with_or_greater: normalized_lowercase(
                query.name_starts_with_or_greater.as_deref(),
            ),
            name_starts_with: normalized_lowercase(query.name_starts_with.as_deref()),
            name_less_than: normalized_lowercase(query.name_less_than.as_deref()),
        }
    }

    fn matches(&self, name: &str) -> bool {
        let normalized = name.to_ascii_lowercase();
        self.search_term
            .as_deref()
            .is_none_or(|term| !term.is_empty() && fold(name).contains(term))
            && self
                .name_starts_with
                .as_deref()
                .is_none_or(|prefix| normalized.starts_with(prefix))
            && self
                .name_starts_with_or_greater
                .as_deref()
                .is_none_or(|floor| normalized.as_str() >= floor)
            && self
                .name_less_than
                .as_deref()
                .is_none_or(|ceiling| normalized.as_str() < ceiling)
    }
}

fn page_items(
    items: Vec<FacetItemResponse>,
    start_index: u32,
    limit: Option<u32>,
) -> Vec<FacetItemResponse> {
    items
        .into_iter()
        .skip(start_index as usize)
        .take(limit.map_or(usize::MAX, |limit| limit as usize))
        .collect()
}

fn facet_item(name: String, server_id: &str, item_type: &'static str) -> FacetItemResponse {
    FacetItemResponse {
        id: name.clone(),
        sort_name: name.clone(),
        name,
        server_id: server_id.to_string(),
        item_type,
        is_folder: true,
        premiere_date: None,
        run_time_ticks: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: BTreeMap::new(),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn is_descending(sort_order: Option<&str>) -> bool {
    sort_order
        .unwrap_or_default()
        .split(',')
        .any(|order| order.trim().eq_ignore_ascii_case("Descending"))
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
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible item facets");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalized_lowercase(value: Option<&str>) -> Option<String> {
    normalized_query_value(value).map(str::to_ascii_lowercase)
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
