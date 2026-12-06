use std::collections::BTreeSet;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::player::{PlayerLibrary, PlayerTitleKind};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryFiltersRequest {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "IncludeItemTypes", alias = "includeItemTypes")]
    include_item_types: Option<String>,
    #[serde(default, alias = "MediaTypes", alias = "mediaTypes")]
    media_types: Option<String>,
    #[serde(default, alias = "IsAiring", alias = "isAiring")]
    is_airing: Option<bool>,
    #[serde(default, alias = "IsMovie", alias = "isMovie")]
    is_movie: Option<bool>,
    #[serde(default, alias = "IsSports", alias = "isSports")]
    is_sports: Option<bool>,
    #[serde(default, alias = "IsKids", alias = "isKids")]
    is_kids: Option<bool>,
    #[serde(default, alias = "IsNews", alias = "isNews")]
    is_news: Option<bool>,
    #[serde(default, alias = "IsSeries", alias = "isSeries")]
    is_series: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryFiltersLegacyResponse {
    genres: Vec<String>,
    tags: Vec<String>,
    official_ratings: Vec<String>,
    years: Vec<i32>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryFiltersResponse {
    genres: Vec<NameGuidPairResponse>,
    tags: Vec<String>,
    audio_languages: Vec<NameValuePairResponse>,
    subtitle_languages: Vec<NameValuePairResponse>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct NameGuidPairResponse {
    name: String,
    id: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct NameValuePairResponse {
    name: String,
    value: String,
}

pub(crate) async fn filters_legacy_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<QueryFiltersRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }
    let years = match filter_years(&state, &actor, &query) {
        Ok(years) => years,
        Err(response) => return response,
    };
    let genres = match filter_genres(&state, &actor, &query) {
        Ok(genres) => genres,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(QueryFiltersLegacyResponse {
            genres,
            tags: Vec::new(),
            official_ratings: Vec::new(),
            years,
        }),
    )
        .into_response()
}

pub(crate) async fn filters_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<QueryFiltersRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }
    let parent_id = match parent_filter(&query) {
        Ok(parent_id) => parent_id,
        Err(response) => return response,
    };
    let genres = match filter_genres_for_parent(&state, &actor, parent_id, &query) {
        Ok(genres) => genre_pairs(genres),
        Err(response) => return response,
    };
    let (audio_languages, subtitle_languages) = if stream_languages_allowed(&query) {
        match state.app.library_media_stream_languages(&actor, parent_id) {
            Ok((audio_languages, subtitle_languages)) => (
                language_pairs(audio_languages),
                language_pairs(subtitle_languages),
            ),
            Err(error) => {
                warn!(%error, "failed to list stream languages for jellyfin-compatible filters");
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    } else {
        (Vec::new(), Vec::new())
    };

    (
        StatusCode::OK,
        Json(QueryFiltersResponse {
            genres,
            tags: Vec::new(),
            audio_languages,
            subtitle_languages,
        }),
    )
        .into_response()
}

fn filter_genres(
    state: &ApiState,
    actor: &ActorContext,
    query: &QueryFiltersRequest,
) -> std::result::Result<Vec<String>, Response> {
    let parent_id = parent_filter(query)?;
    filter_genres_for_parent(state, actor, parent_id, query)
}

fn filter_genres_for_parent(
    state: &ApiState,
    actor: &ActorContext,
    parent_id: Option<LibraryId>,
    query: &QueryFiltersRequest,
) -> std::result::Result<Vec<String>, Response> {
    if !title_allowed(PlayerTitleKind::Movie, query) {
        return Ok(Vec::new());
    }
    state
        .app
        .library_genres_for_parent(actor, parent_id)
        .map_err(|error| {
            warn!(%error, "failed to list genres for jellyfin-compatible filters");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn filter_years(
    state: &ApiState,
    actor: &ActorContext,
    query: &QueryFiltersRequest,
) -> std::result::Result<Vec<i32>, Response> {
    let parent_id = parent_filter(query)?;
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible filters");
        StatusCode::FORBIDDEN.into_response()
    })?;
    let mut years = BTreeSet::new();
    for library in libraries
        .into_iter()
        .filter(|library| parent_id.is_none_or(|parent_id| library.id == parent_id))
    {
        collect_library_years(state, actor, &library, query, &mut years)?;
    }
    Ok(years.into_iter().map(i32::from).collect())
}

fn collect_library_years(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    query: &QueryFiltersRequest,
    years: &mut BTreeSet<u16>,
) -> std::result::Result<(), Response> {
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build internal jellyfin-compatible filters page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = state
            .app
            .player_library(actor, &library.slug, page)
            .map_err(|error| {
                warn!(
                    %error,
                    library_id = %library.id,
                    "failed to list library titles for jellyfin-compatible filters"
                );
                StatusCode::FORBIDDEN.into_response()
            })?;
        let Some(page_result) = page_result else {
            return Ok(());
        };
        let count = page_result.items.len() as u32;
        for card in page_result.items {
            if title_allowed(card.kind, query) {
                if let Some(year) = card
                    .subtitle
                    .as_deref()
                    .and_then(|subtitle| subtitle.parse::<u16>().ok())
                {
                    years.insert(year);
                }
            }
        }
        if count < MAX_LIBRARY_BROWSE_PAGE_LIMIT {
            return Ok(());
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }
}

fn title_allowed(kind: PlayerTitleKind, query: &QueryFiltersRequest) -> bool {
    if !program_category_filters_allow_titles(query) {
        return false;
    }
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
    let include_types = normalized_list(query.include_item_types.as_deref());
    if !include_types.is_empty() && !include_types.iter().any(|included| included == item_type) {
        return false;
    }

    let media_type = match kind {
        PlayerTitleKind::Movie => Some("video"),
        PlayerTitleKind::Series => None,
    };
    let media_types = normalized_list(query.media_types.as_deref());
    media_types.is_empty()
        || media_type.is_some_and(|media_type| media_types.iter().any(|value| value == media_type))
}

fn program_category_filters_allow_titles(query: &QueryFiltersRequest) -> bool {
    query.is_airing != Some(true)
        && query.is_sports != Some(true)
        && query.is_kids != Some(true)
        && query.is_news != Some(true)
}

fn stream_languages_allowed(query: &QueryFiltersRequest) -> bool {
    title_allowed(PlayerTitleKind::Movie, query)
}

fn language_pairs(languages: Vec<String>) -> Vec<NameValuePairResponse> {
    languages
        .into_iter()
        .map(|language| NameValuePairResponse {
            name: language.clone(),
            value: language,
        })
        .collect()
}

fn genre_pairs(genres: Vec<String>) -> Vec<NameGuidPairResponse> {
    genres
        .into_iter()
        .map(|genre| NameGuidPairResponse {
            id: genre.clone(),
            name: genre,
        })
        .collect()
}

fn parent_filter(query: &QueryFiltersRequest) -> std::result::Result<Option<LibraryId>, Response> {
    normalized_query_value(query.parent_id.as_deref())
        .map(|parent_id| parent_id.parse::<LibraryId>())
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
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
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible filters");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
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
