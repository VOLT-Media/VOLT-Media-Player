use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, MovieId, SeasonId, SeriesId};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::images_compat::resolve_primary_image_url;
use crate::schema::{ApiState, is_remote_request, request_actor};

const VOLT_REMOTE_IMAGE_PROVIDER: &str = "Volt";

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct RemoteImagesQuery {
    #[serde(default, alias = "Type", alias = "type")]
    image_type: Option<String>,
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<u32>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<u32>,
    #[serde(default, alias = "ProviderName", alias = "providerName")]
    provider_name: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct RemoteImageDownloadQuery {
    #[serde(default, alias = "Type", alias = "type")]
    image_type: Option<String>,
    #[serde(default, alias = "ImageUrl", alias = "imageUrl")]
    image_url: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct RemoteImageResultResponse {
    images: Vec<RemoteImageInfoResponse>,
    total_record_count: u32,
    providers: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct RemoteImageInfoResponse {
    provider_name: &'static str,
    url: String,
    thumbnail_url: String,
    height: Option<u32>,
    width: Option<u32>,
    community_rating: Option<f64>,
    vote_count: Option<u32>,
    language: Option<String>,
    #[serde(rename = "Type")]
    image_type: &'static str,
    rating_type: &'static str,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ImageProviderInfoResponse {
    name: &'static str,
    supported_images: [&'static str; 1],
}

pub(crate) async fn remote_images_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<RemoteImagesQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_known_item(&state, &actor, &item_id) {
        return response;
    }

    let mut images = Vec::new();
    if primary_image_requested(&query) && volt_provider_requested(&query) {
        match resolve_primary_image_url(&state, &actor, &item_id) {
            Ok(Some(url)) => images.push(remote_primary_image(url)),
            Ok(None) => {}
            Err(response) => return response,
        }
    }

    let total_record_count = images.len() as u32;
    let images = page_remote_images(images, &query);
    let providers = remote_image_provider_names(&query);

    (
        StatusCode::OK,
        Json(RemoteImageResultResponse {
            images,
            total_record_count,
            providers,
        }),
    )
        .into_response()
}

pub(crate) async fn remote_image_providers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_known_item(&state, &actor, &item_id) {
        return response;
    }

    (
        StatusCode::OK,
        Json(vec![ImageProviderInfoResponse {
            name: VOLT_REMOTE_IMAGE_PROVIDER,
            supported_images: ["Primary"],
        }]),
    )
        .into_response()
}

pub(crate) async fn remote_image_download_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<RemoteImageDownloadQuery>,
) -> Response {
    let actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_known_item(&state, &actor, &item_id) {
        return response;
    }

    let Some(image_type) = query
        .image_type
        .as_deref()
        .map(str::trim)
        .filter(|image_type| !image_type.is_empty())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !image_type.eq_ignore_ascii_case("Primary") {
        return StatusCode::NOT_FOUND.into_response();
    }

    let current_url = match resolve_primary_image_url(&state, &actor, &item_id) {
        Ok(Some(url)) => url,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let requested_url = query
        .image_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty());
    if requested_url.is_some_and(|url| url != current_url) {
        return StatusCode::NOT_FOUND.into_response();
    }

    StatusCode::NO_CONTENT.into_response()
}

fn remote_primary_image(url: String) -> RemoteImageInfoResponse {
    RemoteImageInfoResponse {
        provider_name: VOLT_REMOTE_IMAGE_PROVIDER,
        thumbnail_url: url.clone(),
        url,
        height: None,
        width: None,
        community_rating: None,
        vote_count: None,
        language: None,
        image_type: "Primary",
        rating_type: "Score",
    }
}

fn page_remote_images(
    images: Vec<RemoteImageInfoResponse>,
    query: &RemoteImagesQuery,
) -> Vec<RemoteImageInfoResponse> {
    let start_index = query.start_index.unwrap_or_default() as usize;
    let limit = query.limit.map(|limit| limit as usize);
    let iter = images.into_iter().skip(start_index);
    match limit {
        Some(limit) => iter.take(limit).collect(),
        None => iter.collect(),
    }
}

fn remote_image_provider_names(query: &RemoteImagesQuery) -> Vec<String> {
    if !primary_image_requested(query) || !volt_provider_requested(query) {
        return Vec::new();
    }
    vec![VOLT_REMOTE_IMAGE_PROVIDER.to_string()]
}

fn primary_image_requested(query: &RemoteImagesQuery) -> bool {
    query
        .image_type
        .as_deref()
        .map(|image_type| image_type.eq_ignore_ascii_case("Primary"))
        .unwrap_or(true)
}

fn volt_provider_requested(query: &RemoteImagesQuery) -> bool {
    query
        .provider_name
        .as_deref()
        .map(|provider| provider.eq_ignore_ascii_case(VOLT_REMOTE_IMAGE_PROVIDER))
        .unwrap_or(true)
}

fn ensure_known_item(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<(), Response> {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    if let Ok(library_id) = item_id.parse::<LibraryId>() {
        let roots = state.app.library_roots(actor).map_err(|error| {
            warn!(%error, "failed to list roots for jellyfin-compatible remote image lookup");
            StatusCode::FORBIDDEN.into_response()
        })?;
        if roots.iter().any(|root| root.id == library_id) {
            return Ok(());
        }
    }

    if let Ok(movie_id) = item_id.parse::<MovieId>() {
        match state.app.movie(actor, movie_id) {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load movie for jellyfin-compatible remote image lookup");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(series_id) = item_id.parse::<SeriesId>() {
        match state.app.series_detail(actor, series_id) {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load series for jellyfin-compatible remote image lookup");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(season_id) = item_id.parse::<SeasonId>()
        && season_exists(state, actor, season_id)?
    {
        return Ok(());
    }

    Err(StatusCode::NOT_FOUND.into_response())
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
                warn!(%error, "failed to build series page for jellyfin-compatible remote image lookup");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let series_page = state.app.series_list(actor, page).map_err(|error| {
            warn!(%error, "failed to list series for jellyfin-compatible remote image lookup");
            StatusCode::FORBIDDEN.into_response()
        })?;
        for series in &series_page.nodes {
            let Some(detail) = state.app.series_detail(actor, series.id).map_err(|error| {
                warn!(
                    %error,
                    series_id = %series.id,
                    "failed to load series detail for jellyfin-compatible remote image lookup"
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

fn admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = authenticated_actor(state, headers, peer_addr)?;
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(actor)
}
