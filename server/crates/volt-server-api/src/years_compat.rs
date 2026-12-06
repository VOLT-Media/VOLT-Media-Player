use std::collections::BTreeSet;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::player::{PlayerLibrary, PlayerTitleCard, PlayerTitleKind};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct YearsQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<i64>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<i64>,
    #[serde(default, alias = "SortOrder", alias = "sortOrder")]
    sort_order: Option<String>,
    #[serde(default, alias = "IncludeItemTypes", alias = "includeItemTypes")]
    include_item_types: Option<String>,
    #[serde(default, alias = "ExcludeItemTypes", alias = "excludeItemTypes")]
    exclude_item_types: Option<String>,
    #[serde(default, alias = "MediaTypes", alias = "mediaTypes")]
    media_types: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<YearItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct YearItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    production_year: u16,
    sort_name: String,
}

#[derive(Debug, Default)]
struct YearTitleFilters {
    include_item_types: Vec<String>,
    exclude_item_types: Vec<String>,
    media_types: Vec<String>,
}

impl YearTitleFilters {
    fn from_query(query: &YearsQuery) -> Self {
        Self {
            include_item_types: item_type_list(query.include_item_types.as_deref()),
            exclude_item_types: item_type_list(query.exclude_item_types.as_deref()),
            media_types: item_type_list(query.media_types.as_deref()),
        }
    }

    fn allows(&self, kind: PlayerTitleKind) -> bool {
        let item_type = title_item_type(kind);
        if self
            .exclude_item_types
            .iter()
            .any(|excluded| excluded == item_type)
        {
            return false;
        }
        if !self.include_item_types.is_empty()
            && !self
                .include_item_types
                .iter()
                .any(|included| included == item_type)
        {
            return false;
        }

        let media_type = title_media_type(kind);
        self.media_types.is_empty()
            || media_type.is_some_and(|media_type| {
                self.media_types
                    .iter()
                    .any(|requested| requested == media_type)
            })
    }
}

pub(crate) async fn years_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<YearsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    years_response(&state, &actor, user_id, &query)
}

pub(crate) async fn year_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(year): AxumPath<i64>,
    Query(query): Query<YearsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let year = match u16::try_from(year) {
        Ok(year) if year > 0 => year,
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    year_response(&state, &actor, user_id, year, &query)
}

fn years_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &YearsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let start_index = match non_negative_u32(query.start_index) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let limit = match optional_positive_u32(query.limit) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let server_id = match installation_id(state, "years query") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    let filters = YearTitleFilters::from_query(query);
    let years = match visible_years(state, actor, query.parent_id.as_deref(), &filters) {
        Ok(years) => years,
        Err(response) => return response,
    };
    let total_record_count = years.len() as u64;
    let mut years = years.into_iter().collect::<Vec<_>>();
    if is_descending(query.sort_order.as_deref()) {
        years.reverse();
    }
    let items = page_vec(years, start_index, limit)
        .into_iter()
        .map(|year| year_item(year, &server_id))
        .collect();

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

fn year_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    year: u16,
    query: &YearsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "year detail") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let filters = YearTitleFilters::default();
    let years = match visible_years(state, actor, query.parent_id.as_deref(), &filters) {
        Ok(years) => years,
        Err(response) => return response,
    };
    if !years.contains(&year) {
        return StatusCode::NOT_FOUND.into_response();
    }

    (StatusCode::OK, Json(year_item(year, &server_id))).into_response()
}

fn visible_years(
    state: &ApiState,
    actor: &ActorContext,
    parent_id: Option<&str>,
    filters: &YearTitleFilters,
) -> std::result::Result<BTreeSet<u16>, Response> {
    let parent_id = parent_library_id(parent_id)?;
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible years");
        StatusCode::FORBIDDEN.into_response()
    })?;
    let libraries = libraries
        .into_iter()
        .filter(|library| parent_id.is_none_or(|parent_id| library.id == parent_id));

    let mut years = BTreeSet::new();
    for library in libraries {
        collect_library_years(state, actor, &library, filters, &mut years)?;
    }
    Ok(years)
}

fn collect_library_years(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    filters: &YearTitleFilters,
    years: &mut BTreeSet<u16>,
) -> std::result::Result<(), Response> {
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build internal jellyfin-compatible years page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = match state.app.player_library(actor, &library.slug, page) {
            Ok(Some(page_result)) => page_result,
            Ok(None) => break,
            Err(error) => {
                warn!(
                    %error,
                    library_id = %library.id,
                    "failed to scan library for jellyfin-compatible years"
                );
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        };
        years.extend(
            page_result
                .items
                .iter()
                .filter(|card| filters.allows(card.kind))
                .filter_map(title_year),
        );
        if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }
    Ok(())
}

fn title_year(card: &PlayerTitleCard) -> Option<u16> {
    card.subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.trim().parse::<u16>().ok())
        .filter(|year| *year > 0)
}

fn title_item_type(kind: PlayerTitleKind) -> &'static str {
    match kind {
        PlayerTitleKind::Movie => "movie",
        PlayerTitleKind::Series => "series",
    }
}

fn title_media_type(kind: PlayerTitleKind) -> Option<&'static str> {
    match kind {
        PlayerTitleKind::Movie => Some("video"),
        PlayerTitleKind::Series => None,
    }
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

fn year_item(year: u16, server_id: &str) -> YearItemResponse {
    let name = year.to_string();
    YearItemResponse {
        name: name.clone(),
        server_id: server_id.to_string(),
        id: name.clone(),
        item_type: "Year",
        is_folder: true,
        production_year: year,
        sort_name: name,
    }
}

fn parent_library_id(parent_id: Option<&str>) -> std::result::Result<Option<LibraryId>, Response> {
    let Some(parent_id) = normalized_query_value(parent_id) else {
        return Ok(None);
    };
    parent_id
        .parse::<LibraryId>()
        .map(Some)
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<(), Response> {
    if actor.is_system || actor.user_id() == Some(user_id) {
        return Ok(());
    }
    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible years");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn installation_id(state: &ApiState, context: &str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, context, "failed to load installation id");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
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

fn page_vec<T>(items: Vec<T>, start_index: u32, limit: Option<u32>) -> Vec<T> {
    let offset = start_index as usize;
    let limit = limit
        .map(|limit| limit as usize)
        .unwrap_or_else(|| items.len().saturating_sub(offset));
    items.into_iter().skip(offset).take(limit).collect()
}

fn is_descending(sort_order: Option<&str>) -> bool {
    sort_order.is_some_and(|value| {
        value
            .split(',')
            .any(|part| part.eq_ignore_ascii_case("Descending"))
    })
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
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
