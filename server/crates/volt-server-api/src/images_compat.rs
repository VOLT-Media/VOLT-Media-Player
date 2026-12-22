use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Serialize;
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::UserId;
use volt_model::player::PlayerTitleKind;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinImageInfo {
    image_type: &'static str,
    image_index: Option<u32>,
    image_tag: String,
    path: String,
    blur_hash: Option<String>,
    height: Option<u32>,
    width: Option<u32>,
    size: u64,
}

impl JellyfinImageInfo {
    fn primary(url: String) -> Self {
        let image_tag = image_tag(&url);
        Self {
            image_type: "Primary",
            image_index: None,
            image_tag,
            path: url,
            blur_hash: None,
            height: None,
            width: None,
            size: 0,
        }
    }
}

struct PrimaryImageLookup {
    known: bool,
    url: Option<String>,
}

impl PrimaryImageLookup {
    fn found(url: Option<String>) -> Self {
        Self { known: true, url }
    }

    fn unknown() -> Self {
        Self {
            known: false,
            url: None,
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserImageQuery {
    #[serde(default, alias = "userId", alias = "userid")]
    user_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ItemImageDeleteQuery {
    #[serde(default, alias = "imageIndex", alias = "imageindex")]
    image_index: Option<u32>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ItemImageIndexQuery {
    #[serde(default, alias = "newIndex", alias = "newindex")]
    new_index: Option<u32>,
}

pub(crate) async fn user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UserImageQuery>,
) -> Response {
    user_image_response(&state, &headers, peer_addr, query.user_id.as_deref())
}

pub(crate) async fn set_user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UserImageQuery>,
    body: Bytes,
) -> Response {
    save_user_image_response(&state, &headers, peer_addr, query.user_id.as_deref(), &body)
}

pub(crate) async fn delete_user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UserImageQuery>,
) -> Response {
    remove_user_image_response(&state, &headers, peer_addr, query.user_id.as_deref())
}

pub(crate) async fn legacy_set_user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type)): AxumPath<(String, String)>,
    body: Bytes,
) -> Response {
    save_user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()), &body)
}

pub(crate) async fn legacy_set_user_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type, _image_index)): AxumPath<(String, String, u32)>,
    body: Bytes,
) -> Response {
    save_user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()), &body)
}

pub(crate) async fn legacy_delete_user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type)): AxumPath<(String, String)>,
) -> Response {
    remove_user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()))
}

pub(crate) async fn legacy_delete_user_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type, _image_index)): AxumPath<(String, String, u32)>,
) -> Response {
    remove_user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()))
}

fn user_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    raw_user_id: Option<&str>,
) -> Response {
    let actor = match request_actor(&state.app, headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_image_id(&actor, raw_user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    match state.app.user_profile_image_asset(&actor, user_id) {
        Ok(Some(asset)) => (
            StatusCode::OK,
            [(CONTENT_TYPE, asset.content_type)],
            asset.contents,
        )
            .into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user image");
            forbidden_or_unauthorized(&actor)
        }
    }
}

pub(crate) async fn legacy_user_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type)): AxumPath<(String, String)>,
) -> Response {
    user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()))
}

pub(crate) async fn legacy_user_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _image_type, _image_index)): AxumPath<(String, String, u32)>,
) -> Response {
    user_image_response(&state, &headers, peer_addr, Some(user_id.as_str()))
}

pub(crate) async fn named_facet_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((_name, image_type)): AxumPath<(String, String)>,
) -> Response {
    named_facet_image_response(&state, &headers, peer_addr, image_type.as_str(), None)
}

pub(crate) async fn named_facet_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((_name, image_type, image_index)): AxumPath<(String, String, u32)>,
) -> Response {
    named_facet_image_response(
        &state,
        &headers,
        peer_addr,
        image_type.as_str(),
        Some(image_index),
    )
}

pub(crate) async fn item_images_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match resolve_primary_image(&state, &actor, item_id.as_str()) {
        Ok(lookup) if lookup.known => {
            let images = lookup
                .url
                .map(JellyfinImageInfo::primary)
                .into_iter()
                .collect::<Vec<_>>();
            Json(images).into_response()
        }
        Ok(_) => StatusCode::NOT_FOUND.into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn item_image_handler(
    State(state): State<ApiState>,
    headers: axum::http::HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type)): AxumPath<(String, String)>,
) -> Response {
    item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        None,
    )
}

pub(crate) async fn item_image_index_handler(
    State(state): State<ApiState>,
    headers: axum::http::HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type, image_index)): AxumPath<(String, String, u32)>,
) -> Response {
    item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        Some(image_index),
    )
}

pub(crate) async fn set_item_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type)): AxumPath<(String, String)>,
    body: Bytes,
) -> Response {
    set_item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        None,
        &body,
    )
}

pub(crate) async fn set_item_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type, image_index)): AxumPath<(String, String, u32)>,
    body: Bytes,
) -> Response {
    set_item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        Some(image_index),
        &body,
    )
}

pub(crate) async fn update_item_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type, image_index)): AxumPath<(String, String, u32)>,
    Query(query): Query<ItemImageIndexQuery>,
) -> Response {
    update_item_image_index_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        image_index,
        query.new_index,
    )
}

pub(crate) async fn delete_item_image_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type)): AxumPath<(String, String)>,
    Query(query): Query<ItemImageDeleteQuery>,
) -> Response {
    delete_item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        query.image_index,
    )
}

pub(crate) async fn delete_item_image_index_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, image_type, image_index)): AxumPath<(String, String, u32)>,
) -> Response {
    delete_item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        Some(image_index),
    )
}

pub(crate) async fn legacy_item_image_index_handler(
    State(state): State<ApiState>,
    headers: axum::http::HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((
        item_id,
        image_type,
        image_index,
        _tag,
        _format,
        _max_width,
        _max_height,
        _percent_played,
        _unplayed_count,
    )): AxumPath<(String, String, u32, String, String, u32, u32, String, u32)>,
) -> Response {
    item_image_response(
        &state,
        &headers,
        peer_addr,
        item_id.as_str(),
        image_type.as_str(),
        Some(image_index),
    )
}

fn item_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    item_id: &str,
    image_type: &str,
    image_index: Option<u32>,
) -> Response {
    if !image_type.eq_ignore_ascii_case("Primary") || image_index.unwrap_or(0) != 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    if uuid::Uuid::parse_str(item_id).is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let actor = match request_actor(&state.app, headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match state.app.library_item_primary_image_asset(&actor, item_id) {
        Ok(Some(asset)) => {
            return (
                StatusCode::OK,
                [(CONTENT_TYPE, asset.content_type)],
                asset.contents,
            )
                .into_response();
        }
        Ok(None) => {}
        Err(error) => {
            warn!(%error, item_id, "failed to load uploaded jellyfin-compatible item image");
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    match resolve_primary_image_url(state, &actor, item_id) {
        Ok(Some(url)) => Redirect::temporary(&url).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(response) => response,
    }
}

fn set_item_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    item_id: &str,
    image_type: &str,
    image_index: Option<u32>,
    body: &[u8],
) -> Response {
    if !image_type.eq_ignore_ascii_case("Primary") || image_index.unwrap_or(0) != 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let actor = match elevated_actor(state, headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let content_type = match image_content_type(headers) {
        Some(content_type) => content_type,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    match state
        .app
        .save_library_item_primary_image(&actor, item_id, content_type, body)
    {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, item_id, "failed to save jellyfin-compatible item image");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn update_item_image_index_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    item_id: &str,
    image_type: &str,
    image_index: u32,
    new_index: Option<u32>,
) -> Response {
    if !image_type.eq_ignore_ascii_case("Primary") || image_index != 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(new_index) = new_index else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if new_index != 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let actor = match elevated_actor(state, headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match resolve_primary_image(state, &actor, item_id) {
        Ok(lookup) if lookup.known => StatusCode::NO_CONTENT.into_response(),
        Ok(_) => StatusCode::NOT_FOUND.into_response(),
        Err(response) => response,
    }
}

fn delete_item_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    item_id: &str,
    image_type: &str,
    image_index: Option<u32>,
) -> Response {
    if !image_type.eq_ignore_ascii_case("Primary") || image_index.unwrap_or(0) != 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let actor = match elevated_actor(state, headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    match state.app.delete_library_item_primary_image(&actor, item_id) {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, item_id, "failed to delete jellyfin-compatible item image");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn save_user_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    raw_user_id: Option<&str>,
    body: &[u8],
) -> Response {
    let actor = match request_actor(&state.app, headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if !actor.is_authenticated() && !actor.is_system {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let user_id = match requested_user_image_id(&actor, raw_user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let content_type = match image_content_type(headers) {
        Some(content_type) => content_type,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };

    match state
        .app
        .save_user_profile_image(&actor, user_id, content_type, body)
    {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to save jellyfin-compatible user image");
            if error.to_string().contains("incorrect ContentType")
                || error.to_string().contains("invalid base64 image data")
            {
                StatusCode::BAD_REQUEST.into_response()
            } else {
                forbidden_or_unauthorized(&actor)
            }
        }
    }
}

fn remove_user_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    raw_user_id: Option<&str>,
) -> Response {
    let actor = match request_actor(&state.app, headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if !actor.is_authenticated() && !actor.is_system {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let user_id = match requested_user_image_id(&actor, raw_user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };

    match state.app.delete_user_profile_image(&actor, user_id) {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to delete jellyfin-compatible user image");
            forbidden_or_unauthorized(&actor)
        }
    }
}

fn named_facet_image_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    image_type: &str,
    image_index: Option<u32>,
) -> Response {
    match request_actor(&state.app, headers, is_away_from_home(peer_addr)) {
        Ok(_) => {}
        Err(response) => return response,
    }
    if !image_type.eq_ignore_ascii_case("Primary") || image_index.unwrap_or(0) != 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = request_actor(&state.app, headers, is_away_from_home(peer_addr))?;
    if actor.is_admin() {
        Ok(actor)
    } else if actor.is_authenticated() {
        Err(StatusCode::FORBIDDEN.into_response())
    } else {
        Err(StatusCode::UNAUTHORIZED.into_response())
    }
}

fn forbidden_or_unauthorized(actor: &ActorContext) -> Response {
    if actor.is_authenticated() || actor.is_system {
        StatusCode::FORBIDDEN.into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn image_content_type(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn requested_user_image_id(
    actor: &ActorContext,
    user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match user_id {
        Some(user_id) => user_id
            .parse::<UserId>()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::BAD_REQUEST.into_response()),
    }
}

pub(crate) fn resolve_primary_image_url(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<Option<String>, Response> {
    resolve_primary_image(state, actor, item_id).map(|lookup| lookup.url)
}

fn resolve_primary_image(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<PrimaryImageLookup, Response> {
    uuid::Uuid::parse_str(item_id).map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible item image");
        StatusCode::FORBIDDEN.into_response()
    })?;

    for library in libraries {
        let mut offset = 0_u32;
        loop {
            let page =
                LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                    warn!(%error, "failed to build internal jellyfin-compatible image page");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                })?;
            let page_result = match state.app.player_library(actor, &library.slug, page) {
                Ok(Some(page_result)) => page_result,
                Ok(None) => break,
                Err(error) => {
                    warn!(
                        %error,
                        library_id = %library.id,
                        item_id,
                        "failed to scan library for jellyfin-compatible item image"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            };
            for card in page_result.items {
                if jellyfin_guid_matches(item_id, &title_id(&card.title_ref)) {
                    if let Some(poster_url) = card.poster_url {
                        return Ok(PrimaryImageLookup::found(Some(poster_url)));
                    }
                    let url = state
                        .app
                        .player_title(actor, &library.slug, &card.title_slug)
                        .map(|detail| detail.and_then(|detail| detail.poster_url))
                        .map_err(|error| {
                            warn!(
                                %error,
                                item_id,
                                "failed to load title for jellyfin-compatible item image"
                            );
                            StatusCode::FORBIDDEN.into_response()
                        })?;
                    return Ok(PrimaryImageLookup::found(url));
                }
                if card.kind != PlayerTitleKind::Series {
                    continue;
                }
                let Some(detail) = state
                    .app
                    .player_title(actor, &library.slug, &card.title_slug)
                    .map_err(|error| {
                        warn!(
                            %error,
                            item_id,
                            "failed to load series while resolving jellyfin-compatible image"
                        );
                        StatusCode::FORBIDDEN.into_response()
                    })?
                else {
                    continue;
                };
                for season in detail.seasons {
                    let Some(season_detail) = state
                        .app
                        .player_season(
                            actor,
                            &library.slug,
                            &detail.title_slug,
                            &season.season_slug,
                        )
                        .map_err(|error| {
                            warn!(
                                %error,
                                item_id,
                                season_id = %season.season_id,
                                "failed to load season while resolving jellyfin-compatible image"
                            );
                            StatusCode::FORBIDDEN.into_response()
                        })?
                    else {
                        continue;
                    };
                    if jellyfin_guid_matches(season_detail.season_id, item_id) {
                        return Ok(PrimaryImageLookup::found(
                            season_detail
                                .poster_url
                                .or_else(|| detail.poster_url.clone()),
                        ));
                    }
                    if season_detail
                        .episodes
                        .iter()
                        .any(|episode| jellyfin_guid_matches(episode.episode_id, item_id))
                    {
                        return Ok(PrimaryImageLookup::found(
                            season_detail
                                .poster_url
                                .or_else(|| detail.poster_url.clone()),
                        ));
                    }
                }
            }
            if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
                break;
            }
            offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
        }
    }

    Ok(PrimaryImageLookup::unknown())
}

pub(crate) fn image_tag(url: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0001_0000_01b3);
    }
    format!("{hash:016x}")
}

fn title_id(title_ref: &str) -> String {
    title_ref
        .split_once(':')
        .map(|(_, id)| jellyfin_guid_string(id))
        .unwrap_or_else(|| jellyfin_guid_string(title_ref))
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn jellyfin_guid_matches(id: impl std::fmt::Display, expected: &str) -> bool {
    let value = id.to_string();
    if value.eq_ignore_ascii_case(expected) {
        return true;
    }

    let compact: String = value.chars().filter(|ch| *ch != '-').collect();
    compact.eq_ignore_ascii_case(expected)
}
