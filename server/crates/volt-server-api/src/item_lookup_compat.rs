use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tracing::warn;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId};
use volt_model::library::{MetadataExternalRef, MovieDetail, SeriesDetail};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::commands::{
    UpdateEpisodeMetadata, UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LookupItemKind {
    CollectionFolder,
    Episode,
    Movie,
    Season,
    Series,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ExternalIdInfoResponse {
    name: &'static str,
    key: &'static str,
    #[serde(rename = "Type")]
    media_type: Option<&'static str>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct RemoteSearchQuery {
    #[serde(default, alias = "SearchInfo")]
    search_info: RemoteSearchInfo,
    #[serde(flatten)]
    direct: RemoteSearchInfo,
}

#[derive(Debug, Default, serde::Deserialize)]
struct RemoteSearchInfo {
    #[serde(default, alias = "ItemId")]
    item_id: Option<String>,
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "Year")]
    year: Option<u16>,
    #[serde(default, alias = "ProviderIds")]
    provider_ids: BTreeMap<String, String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct RemoteSearchResultResponse {
    name: String,
    provider_ids: BTreeMap<String, String>,
    production_year: Option<u16>,
    index_number: Option<u32>,
    index_number_end: Option<u32>,
    parent_index_number: Option<u32>,
    premiere_date: Option<String>,
    image_url: Option<String>,
    search_provider_name: &'static str,
    overview: Option<String>,
    album_artist: Option<Value>,
    artists: Vec<Value>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApplyRemoteSearchResult {
    #[serde(alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "ProviderIds")]
    provider_ids: BTreeMap<String, String>,
    #[serde(alias = "ProductionYear")]
    production_year: Option<u16>,
    #[serde(alias = "IndexNumber")]
    index_number: Option<u32>,
    #[serde(alias = "ParentIndexNumber")]
    parent_index_number: Option<u32>,
    #[serde(alias = "PremiereDate")]
    premiere_date: Option<String>,
    #[serde(alias = "ImageUrl")]
    image_url: Option<String>,
    #[serde(alias = "Overview")]
    overview: Option<String>,
}

pub(crate) async fn external_id_infos_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let kind = match lookup_item_kind(&state, &actor, &item_id) {
        Ok(Some(kind)) => kind,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };

    (StatusCode::OK, Json(external_id_infos(kind))).into_response()
}

pub(crate) async fn remote_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = required_json_body::<Value>(&body, "remote search") {
        return response;
    }

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn movie_remote_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let query = match required_json_body::<RemoteSearchQuery>(&body, "movie remote search") {
        Ok(query) => query,
        Err(response) => return response,
    };

    match movie_remote_search_results(&state, &actor, &query) {
        Ok(results) => (StatusCode::OK, Json(results)).into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn series_remote_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let query = match required_json_body::<RemoteSearchQuery>(&body, "series remote search") {
        Ok(query) => query,
        Err(response) => return response,
    };

    match series_remote_search_results(&state, &actor, &query) {
        Ok(results) => (StatusCode::OK, Json(results)).into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn remote_search_elevated_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = required_json_body::<Value>(&body, "elevated remote search") {
        return response;
    }

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn apply_remote_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let payload = match required_json_body::<ApplyRemoteSearchResult>(&body, "apply remote search")
    {
        Ok(payload) => payload,
        Err(response) => return response,
    };
    let kind = match lookup_item_kind(&state, &actor, &item_id) {
        Ok(Some(kind)) => kind,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };

    match kind {
        LookupItemKind::Movie => apply_movie_remote_search(&state, &actor, &item_id, payload),
        LookupItemKind::Series => apply_series_remote_search(&state, &actor, &item_id, payload),
        LookupItemKind::Season => apply_season_remote_search(&state, &actor, &item_id, payload),
        LookupItemKind::Episode => apply_episode_remote_search(&state, &actor, &item_id, payload),
        LookupItemKind::CollectionFolder => StatusCode::NO_CONTENT.into_response(),
    }
}

fn movie_remote_search_results(
    state: &ApiState,
    actor: &ActorContext,
    query: &RemoteSearchQuery,
) -> std::result::Result<Vec<RemoteSearchResultResponse>, Response> {
    let search = query.search_info();
    if search.is_empty() {
        return Ok(Vec::new());
    }

    if let Some(item_id) = search
        .item_id
        .as_deref()
        .and_then(|value| value.parse().ok())
    {
        return state
            .app
            .movie(actor, item_id)
            .map(|movie| {
                movie
                    .filter(|movie| search.matches_movie(movie))
                    .map(movie_remote_search_result)
                    .into_iter()
                    .collect()
            })
            .map_err(|error| {
                warn!(%error, "failed to load movie for jellyfin-compatible remote search");
                StatusCode::FORBIDDEN.into_response()
            });
    }

    let mut results = Vec::new();
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build movie page for jellyfin-compatible remote search");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let movies = state.app.movies(actor, page).map_err(|error| {
            warn!(%error, "failed to list movies for jellyfin-compatible remote search");
            StatusCode::FORBIDDEN.into_response()
        })?;
        for movie in &movies.nodes {
            if !search.matches_title(&movie.title, movie.release_year) {
                continue;
            }
            if let Some(detail) = state.app.movie(actor, movie.id).map_err(|error| {
                warn!(%error, movie_id = %movie.id, "failed to load movie detail for jellyfin-compatible remote search");
                StatusCode::FORBIDDEN.into_response()
            })? && search.matches_movie(&detail)
            {
                results.push(movie_remote_search_result(detail));
            }
        }
        if movies.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }

    Ok(results)
}

fn series_remote_search_results(
    state: &ApiState,
    actor: &ActorContext,
    query: &RemoteSearchQuery,
) -> std::result::Result<Vec<RemoteSearchResultResponse>, Response> {
    let search = query.search_info();
    if search.is_empty() {
        return Ok(Vec::new());
    }

    if let Some(item_id) = search
        .item_id
        .as_deref()
        .and_then(|value| value.parse().ok())
    {
        return state
            .app
            .series_detail(actor, item_id)
            .map(|series| {
                series
                    .filter(|series| search.matches_series(series))
                    .map(series_remote_search_result)
                    .into_iter()
                    .collect()
            })
            .map_err(|error| {
                warn!(%error, "failed to load series for jellyfin-compatible remote search");
                StatusCode::FORBIDDEN.into_response()
            });
    }

    let mut results = Vec::new();
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build series page for jellyfin-compatible remote search");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let series_page = state.app.series_list(actor, page).map_err(|error| {
            warn!(%error, "failed to list series for jellyfin-compatible remote search");
            StatusCode::FORBIDDEN.into_response()
        })?;
        for series in &series_page.nodes {
            if !search.matches_title(&series.title, series.year) {
                continue;
            }
            if let Some(detail) = state.app.series_detail(actor, series.id).map_err(|error| {
                warn!(%error, series_id = %series.id, "failed to load series detail for jellyfin-compatible remote search");
                StatusCode::FORBIDDEN.into_response()
            })? && search.matches_series(&detail)
            {
                results.push(series_remote_search_result(detail));
            }
        }
        if series_page.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }

    Ok(results)
}

fn apply_movie_remote_search(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    payload: ApplyRemoteSearchResult,
) -> Response {
    let movie_id = match item_id.parse::<MovieId>() {
        Ok(movie_id) => movie_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let movie = match state.app.movie(actor, movie_id) {
        Ok(Some(movie)) => movie,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to load movie for jellyfin-compatible remote search apply");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let update = UpdateMovieMetadata {
        title: payload.title_or(&movie.title),
        sort_title: movie.sort_title,
        summary: payload
            .normalized_overview()
            .or_else(|| movie.summary.clone()),
        release_year: payload.release_year().or(movie.release_year),
        genres: None,
        external_refs: payload.external_refs(),
    };
    match state.app.update_movie_metadata(actor, movie_id, update) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to apply jellyfin-compatible movie remote search result");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn apply_series_remote_search(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    payload: ApplyRemoteSearchResult,
) -> Response {
    let series_id = match item_id.parse::<SeriesId>() {
        Ok(series_id) => series_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let series = match state.app.series_detail(actor, series_id) {
        Ok(Some(series)) => series,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to load series for jellyfin-compatible remote search apply");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let update = UpdateSeriesMetadata {
        title: payload.title_or(&series.title),
        sort_title: series.sort_title,
        summary: payload
            .normalized_overview()
            .or_else(|| series.summary.clone()),
        release_year: payload.release_year().or(series.year),
        first_aired_on: payload
            .normalized_premiere_date()
            .or_else(|| series.first_aired_on.clone()),
        image_url: payload.normalized_image_url().or(series.poster_url),
        external_refs: payload.external_refs(),
    };
    match state.app.update_series_metadata(actor, series_id, update) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to apply jellyfin-compatible series remote search result");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn apply_season_remote_search(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    payload: ApplyRemoteSearchResult,
) -> Response {
    let season_id = match item_id.parse::<SeasonId>() {
        Ok(season_id) => season_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let update = UpdateSeasonMetadata {
        title: payload
            .name
            .as_deref()
            .and_then(normalized_str)
            .map(str::to_string),
        season_number: payload.index_number,
        external_refs: payload.external_refs(),
    };
    match state.app.update_season_metadata(actor, season_id, update) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to apply jellyfin-compatible season remote search result");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn apply_episode_remote_search(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    payload: ApplyRemoteSearchResult,
) -> Response {
    let episode_id = match item_id.parse::<EpisodeId>() {
        Ok(episode_id) => episode_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let episode = match state.app.episode(actor, episode_id) {
        Ok(Some(episode)) => episode,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to load episode for jellyfin-compatible remote search apply");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let update = UpdateEpisodeMetadata {
        title: payload.title_or(&episode.title),
        summary: payload
            .normalized_overview()
            .or_else(|| episode.summary.clone()),
        season_number: payload.parent_index_number,
        episode_number: payload.index_number,
        aired_on: payload
            .normalized_premiere_date()
            .or_else(|| episode.aired_on.clone()),
        external_refs: payload.external_refs(),
    };
    match state.app.update_episode_metadata(actor, episode_id, update) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to apply jellyfin-compatible episode remote search result");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

impl RemoteSearchQuery {
    fn search_info(&self) -> RemoteSearchInfo {
        self.search_info.merged_with(&self.direct)
    }
}

impl RemoteSearchInfo {
    fn merged_with(&self, direct: &Self) -> Self {
        let mut provider_ids = self.provider_ids.clone();
        provider_ids.extend(direct.provider_ids.clone());
        Self {
            item_id: self.item_id.clone().or_else(|| direct.item_id.clone()),
            name: self.name.clone().or_else(|| direct.name.clone()),
            year: self.year.or(direct.year),
            provider_ids,
        }
    }

    fn is_empty(&self) -> bool {
        self.item_id.as_deref().is_none_or(str::is_empty)
            && self.name.as_deref().is_none_or(str::is_empty)
            && self.year.is_none()
            && self.provider_ids.is_empty()
    }

    fn matches_title(&self, title: &str, year: Option<u16>) -> bool {
        if let Some(query_year) = self.year
            && year != Some(query_year)
        {
            return false;
        }
        let Some(name) = self
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            return true;
        };
        title.eq_ignore_ascii_case(name)
    }

    fn matches_movie(&self, movie: &MovieDetail) -> bool {
        self.matches_title(&movie.title, movie.release_year)
            && provider_ids_match(&self.provider_ids, &movie.external_refs)
    }

    fn matches_series(&self, series: &SeriesDetail) -> bool {
        self.matches_title(&series.title, series.year)
            && provider_ids_match(&self.provider_ids, &series.external_refs)
    }
}

impl ApplyRemoteSearchResult {
    fn title_or(&self, fallback: &str) -> String {
        self.name
            .as_deref()
            .and_then(normalized_str)
            .unwrap_or(fallback)
            .to_string()
    }

    fn release_year(&self) -> Option<u16> {
        self.production_year
            .or_else(|| year_from_date(self.premiere_date.as_deref()))
    }

    fn normalized_premiere_date(&self) -> Option<String> {
        normalized_date_string(self.premiere_date.as_deref())
    }

    fn normalized_image_url(&self) -> Option<String> {
        self.image_url
            .as_deref()
            .and_then(normalized_str)
            .map(str::to_string)
    }

    fn normalized_overview(&self) -> Option<String> {
        self.overview
            .as_deref()
            .and_then(normalized_str)
            .map(str::to_string)
    }

    fn external_refs(&self) -> Vec<MetadataExternalRef> {
        self.provider_ids
            .iter()
            .filter_map(|(namespace, value)| {
                let namespace = namespace.trim();
                let value = value.trim();
                (!namespace.is_empty() && !value.is_empty()).then(|| MetadataExternalRef {
                    namespace: namespace.to_string(),
                    value: value.to_string(),
                })
            })
            .collect()
    }
}

fn movie_remote_search_result(movie: MovieDetail) -> RemoteSearchResultResponse {
    RemoteSearchResultResponse {
        name: movie.title,
        provider_ids: provider_ids_from_refs(&movie.external_refs),
        production_year: movie.release_year,
        index_number: None,
        index_number_end: None,
        parent_index_number: None,
        premiere_date: None,
        image_url: movie.poster_url,
        search_provider_name: "Volt",
        overview: movie.summary,
        album_artist: None,
        artists: Vec::new(),
    }
}

fn series_remote_search_result(series: SeriesDetail) -> RemoteSearchResultResponse {
    RemoteSearchResultResponse {
        name: series.title,
        provider_ids: provider_ids_from_refs(&series.external_refs),
        production_year: series.year,
        index_number: None,
        index_number_end: None,
        parent_index_number: None,
        premiere_date: series.first_aired_on,
        image_url: series.poster_url,
        search_provider_name: "Volt",
        overview: series.summary,
        album_artist: None,
        artists: Vec::new(),
    }
}

fn provider_ids_from_refs(refs: &[MetadataExternalRef]) -> BTreeMap<String, String> {
    refs.iter()
        .map(|external_ref| {
            (
                jellyfin_provider_key(&external_ref.namespace).to_string(),
                external_ref.value.clone(),
            )
        })
        .collect()
}

fn provider_ids_match(requested: &BTreeMap<String, String>, refs: &[MetadataExternalRef]) -> bool {
    if requested.is_empty() {
        return true;
    }
    let available = provider_ids_from_refs(refs);
    requested.iter().all(|(key, value)| {
        available
            .get(jellyfin_provider_key(key))
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(value))
    })
}

fn jellyfin_provider_key(namespace: &str) -> &str {
    if namespace.eq_ignore_ascii_case("imdb") {
        "Imdb"
    } else if namespace.eq_ignore_ascii_case("tmdb") {
        "Tmdb"
    } else if namespace.eq_ignore_ascii_case("tvdb") {
        "Tvdb"
    } else {
        namespace
    }
}

fn normalized_str(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn normalized_date_string(value: Option<&str>) -> Option<String> {
    let value = normalized_str(value?)?;
    Some(value.split('T').next().unwrap_or(value).to_string())
}

fn year_from_date(value: Option<&str>) -> Option<u16> {
    let date = normalized_str(value?)?;
    let year = date.get(0..4)?;
    year.parse().ok()
}

pub(crate) fn lookup_item_kind(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<Option<LookupItemKind>, Response> {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    if let Ok(library_id) = item_id.parse::<LibraryId>() {
        let roots = state.app.library_roots(actor).map_err(|error| {
            warn!(%error, "failed to list roots for jellyfin-compatible external id lookup");
            StatusCode::FORBIDDEN.into_response()
        })?;
        if roots.iter().any(|root| root.id == library_id) {
            return Ok(Some(LookupItemKind::CollectionFolder));
        }
    }

    if let Ok(movie_id) = item_id.parse::<MovieId>() {
        match state.app.movie(actor, movie_id) {
            Ok(Some(_)) => return Ok(Some(LookupItemKind::Movie)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load movie for jellyfin-compatible external id lookup");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(series_id) = item_id.parse::<SeriesId>() {
        match state.app.series_detail(actor, series_id) {
            Ok(Some(_)) => return Ok(Some(LookupItemKind::Series)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load series for jellyfin-compatible external id lookup");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(episode_id) = item_id.parse::<EpisodeId>() {
        match state.app.episode(actor, episode_id) {
            Ok(Some(_)) => return Ok(Some(LookupItemKind::Episode)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load episode for jellyfin-compatible external id lookup");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(season_id) = item_id.parse::<SeasonId>()
        && season_exists(state, actor, season_id)?
    {
        return Ok(Some(LookupItemKind::Season));
    }

    Ok(None)
}

fn season_exists(
    state: &ApiState,
    actor: &ActorContext,
    season_id: SeasonId,
) -> std::result::Result<bool, Response> {
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build series page for jellyfin-compatible season lookup");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let series_page = state.app.series_list(actor, page).map_err(|error| {
            warn!(%error, "failed to list series for jellyfin-compatible season lookup");
            StatusCode::FORBIDDEN.into_response()
        })?;
        for series in &series_page.nodes {
            let Some(detail) = state.app.series_detail(actor, series.id).map_err(|error| {
                warn!(
                    %error,
                    series_id = %series.id,
                    "failed to load series detail for jellyfin-compatible season lookup"
                );
                StatusCode::FORBIDDEN.into_response()
            })?
            else {
                continue;
            };
            if detail.seasons.iter().any(|season| season.id == season_id) {
                return Ok(true);
            }
        }
        if series_page.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }

    Ok(false)
}

pub(crate) fn external_id_infos(kind: LookupItemKind) -> Vec<ExternalIdInfoResponse> {
    match kind {
        LookupItemKind::CollectionFolder => Vec::new(),
        LookupItemKind::Episode => vec![
            external_id("IMDb", "imdb", Some("Episode")),
            external_id("TheMovieDb", "tmdb", Some("Episode")),
        ],
        LookupItemKind::Movie => vec![
            external_id("IMDb", "imdb", Some("Movie")),
            external_id("TheMovieDb", "tmdb", Some("Movie")),
        ],
        LookupItemKind::Season => vec![external_id("TheMovieDb", "tmdb", Some("Season"))],
        LookupItemKind::Series => vec![
            external_id("IMDb", "imdb", Some("Series")),
            external_id("TheMovieDb", "tmdb", Some("Series")),
            external_id("TheTVDB", "tvdb", Some("Series")),
        ],
    }
}

fn external_id(
    name: &'static str,
    key: &'static str,
    media_type: Option<&'static str>,
) -> ExternalIdInfoResponse {
    ExternalIdInfoResponse {
        name,
        key,
        media_type,
    }
}

fn required_json_body<T>(body: &[u8], label: &'static str) -> std::result::Result<T, Response>
where
    T: DeserializeOwned,
{
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, label, "failed to parse jellyfin-compatible item lookup body");
        StatusCode::BAD_REQUEST.into_response()
    })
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

fn elevated_actor(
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
