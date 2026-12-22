use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{MovieId, UserId};
use volt_model::player::PlayerTitleKind;
use volt_server_core::audit::model::ActionContext;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};
use volt_server_core::personalization::model::UserItemData;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct UserDataQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "DatePlayed", alias = "datePlayed")]
    date_played: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct RatingQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "Likes", alias = "likes")]
    likes: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateUserDataRequest {
    #[serde(default, alias = "isFavorite")]
    is_favorite: Option<bool>,
    #[serde(default, alias = "likes")]
    likes: Option<bool>,
    #[serde(default, alias = "rating")]
    rating: Option<f64>,
    #[serde(default, alias = "played")]
    played: Option<bool>,
    #[serde(default, alias = "playbackPositionTicks")]
    playback_position_ticks: Option<u64>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserItemDataResponse {
    rating: Option<f64>,
    played_percentage: Option<f64>,
    unplayed_item_count: Option<u32>,
    playback_position_ticks: u64,
    play_count: u32,
    is_favorite: bool,
    likes: Option<bool>,
    last_played_date: Option<String>,
    played: bool,
    key: String,
    item_id: String,
}

pub(crate) async fn user_data_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    user_data_response(&state, &actor, user_id, item_id.as_str())
}

pub(crate) async fn legacy_user_data_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    user_data_response(&state, &actor, user_id, item_id.as_str())
}

pub(crate) async fn user_data_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
    Json(payload): Json<UpdateUserDataRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    update_user_data_response(&state, &action, &actor, user_id, item_id.as_str(), payload)
}

pub(crate) async fn legacy_user_data_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
    Json(payload): Json<UpdateUserDataRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    update_user_data_response(&state, &action, &actor, user_id, item_id.as_str(), payload)
}

pub(crate) async fn favorite_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_favorite_response(&state, &action, &actor, user_id, item_id.as_str(), true)
}

pub(crate) async fn unfavorite_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_favorite_response(&state, &action, &actor, user_id, item_id.as_str(), false)
}

pub(crate) async fn legacy_favorite_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_favorite_response(&state, &action, &actor, user_id, item_id.as_str(), true)
}

pub(crate) async fn legacy_unfavorite_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_favorite_response(&state, &action, &actor, user_id, item_id.as_str(), false)
}

pub(crate) async fn rating_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<RatingQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_rating_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        query.likes.map(rating_from_likes),
    )
}

pub(crate) async fn delete_rating_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_rating_response(&state, &action, &actor, user_id, item_id.as_str(), None)
}

pub(crate) async fn legacy_rating_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
    Query(query): Query<RatingQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_rating_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        query.likes.map(rating_from_likes),
    )
}

pub(crate) async fn legacy_delete_rating_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_rating_response(&state, &action, &actor, user_id, item_id.as_str(), None)
}

pub(crate) async fn played_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let date_played_ms = match parse_jellyfin_date_played_ms(query.date_played.as_deref()) {
        Ok(date_played_ms) => date_played_ms,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_played_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        true,
        date_played_ms,
    )
}

pub(crate) async fn unplayed_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_played_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        false,
        None,
    )
}

pub(crate) async fn legacy_played_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
    Query(query): Query<UserDataQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let date_played_ms = match parse_jellyfin_date_played_ms(query.date_played.as_deref()) {
        Ok(date_played_ms) => date_played_ms,
        Err(response) => return response,
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_played_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        true,
        date_played_ms,
    )
}

pub(crate) async fn legacy_unplayed_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    set_played_response(
        &state,
        &action,
        &actor,
        user_id,
        item_id.as_str(),
        false,
        None,
    )
}

fn user_data_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
) -> Response {
    let item_ref = match resolve_item_ref(state, actor, user_id, item_id) {
        Ok(item_ref) => item_ref,
        Err(response) => return response,
    };
    match state.app.user_item_data(actor, &item_ref) {
        Ok(data) => user_item_data_ok_response(state, actor, &item_ref, data),
        Err(error) => {
            warn!(%error, item_id, "failed to load jellyfin-compatible user item data");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn update_user_data_response(
    state: &ApiState,
    action: &ActionContext,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    payload: UpdateUserDataRequest,
) -> Response {
    let item_ref = match resolve_item_ref(state, actor, user_id, item_id) {
        Ok(item_ref) => item_ref,
        Err(response) => return response,
    };
    let mut data = match state.app.user_item_data(actor, &item_ref) {
        Ok(data) => data,
        Err(error) => {
            warn!(%error, item_id, "failed to load jellyfin-compatible user item data before update");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    if let Some(is_favorite) = payload.is_favorite {
        data = match state.app.set_user_item_favorite_with_action(
            action,
            actor,
            &item_ref,
            is_favorite,
        ) {
            Ok(data) => data,
            Err(error) => {
                warn!(%error, item_id, is_favorite, "failed to update jellyfin-compatible favorite state");
                return StatusCode::FORBIDDEN.into_response();
            }
        };
    }
    if payload.likes.is_some() || payload.rating.is_some() {
        let rating = payload
            .rating
            .or_else(|| payload.likes.map(rating_from_likes));
        data = match state
            .app
            .set_user_item_rating_with_action(action, actor, &item_ref, rating)
        {
            Ok(data) => data,
            Err(error) => {
                warn!(%error, item_id, "failed to update jellyfin-compatible user item rating");
                return StatusCode::FORBIDDEN.into_response();
            }
        };
    }
    if let Some(played) = payload.played {
        data = match state
            .app
            .set_user_item_played_with_action(action, actor, &item_ref, played, None)
        {
            Ok(data) => data,
            Err(error) => {
                warn!(%error, item_id, played, "failed to update jellyfin-compatible played state");
                return StatusCode::FORBIDDEN.into_response();
            }
        };
    }
    // Last: marking something watched or not clears its position.
    if let Some(playback_position_ticks) = payload.playback_position_ticks {
        let position_ms = jellyfin_ticks_to_ms(playback_position_ticks);
        if let Err(response) = set_playback_position_ms_for_item_ref(
            state,
            action,
            actor,
            &item_ref,
            position_ms,
            item_id,
        ) {
            return response;
        }
    }
    user_item_data_ok_response(state, actor, &item_ref, data)
}

fn set_favorite_response(
    state: &ApiState,
    action: &ActionContext,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    is_favorite: bool,
) -> Response {
    let item_ref = match resolve_item_ref(state, actor, user_id, item_id) {
        Ok(item_ref) => item_ref,
        Err(response) => return response,
    };
    match state
        .app
        .set_user_item_favorite_with_action(action, actor, &item_ref, is_favorite)
    {
        Ok(data) => user_item_data_ok_response(state, actor, &item_ref, data),
        Err(error) => {
            warn!(%error, item_id, is_favorite, "failed to update jellyfin-compatible favorite state");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn set_rating_response(
    state: &ApiState,
    action: &ActionContext,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    personal_rating: Option<f64>,
) -> Response {
    let item_ref = match resolve_item_ref(state, actor, user_id, item_id) {
        Ok(item_ref) => item_ref,
        Err(response) => return response,
    };
    match state
        .app
        .set_user_item_rating_with_action(action, actor, &item_ref, personal_rating)
    {
        Ok(data) => user_item_data_ok_response(state, actor, &item_ref, data),
        Err(error) => {
            warn!(%error, item_id, "failed to update jellyfin-compatible user item rating");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn set_played_response(
    state: &ApiState,
    action: &ActionContext,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    played: bool,
    last_played_at_ms: Option<u64>,
) -> Response {
    let item_ref = match resolve_item_ref(state, actor, user_id, item_id) {
        Ok(item_ref) => item_ref,
        Err(response) => return response,
    };
    match state.app.set_user_item_played_with_action(
        action,
        actor,
        &item_ref,
        played,
        last_played_at_ms,
    ) {
        Ok(data) => user_item_data_ok_response(state, actor, &item_ref, data),
        Err(error) => {
            warn!(%error, item_id, played, "failed to update jellyfin-compatible played state");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn resolve_item_ref(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
) -> std::result::Result<String, Response> {
    ensure_requested_user_is_actor(actor, user_id)?;
    item_id
        .parse::<MovieId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible user data");
        StatusCode::FORBIDDEN.into_response()
    })?;

    for library in libraries {
        let mut offset = 0_u32;
        loop {
            let page =
                LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                    warn!(%error, "failed to build internal jellyfin-compatible user-data page");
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
                        "failed to scan library for jellyfin-compatible user data"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            };
            for card in page_result.items {
                if jellyfin_guid_matches(item_id, &title_id(&card.title_ref)) {
                    return Ok(card.title_ref);
                }
                if card.kind != PlayerTitleKind::Series {
                    continue;
                }
                let Some(detail) = state
                    .app
                    .player_title(actor, &library.slug, &card.title_slug)
                    .map_err(|error| {
                        warn!(%error, item_id, "failed to load series while resolving jellyfin-compatible user data");
                        StatusCode::FORBIDDEN.into_response()
                    })?
                else {
                    continue;
                };
                for season in detail.seasons {
                    let Some(season_detail) = state
                        .app
                        .player_season(actor, &library.slug, &detail.title_slug, &season.season_slug)
                        .map_err(|error| {
                            warn!(%error, item_id, season_id = %season.season_id, "failed to load season while resolving jellyfin-compatible user data");
                            StatusCode::FORBIDDEN.into_response()
                        })?
                    else {
                        continue;
                    };
                    if let Some(episode) = season_detail
                        .episodes
                        .into_iter()
                        .find(|episode| jellyfin_guid_matches(episode.episode_id, item_id))
                    {
                        return Ok(episode.playable_ref);
                    }
                }
            }
            if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
                break;
            }
            offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
        }
    }

    Err(StatusCode::NOT_FOUND.into_response())
}

fn user_item_data_ok_response(
    state: &ApiState,
    actor: &ActorContext,
    item_ref: &str,
    data: UserItemData,
) -> Response {
    let playback_position_ms = match playback_position_ms_for_item_ref(state, actor, item_ref) {
        Ok(position_ms) => position_ms,
        Err(response) => return response,
    };
    (
        StatusCode::OK,
        Json(user_item_data_response(data, playback_position_ms)),
    )
        .into_response()
}

fn user_item_data_response(
    data: UserItemData,
    playback_position_ms: Option<u64>,
) -> UserItemDataResponse {
    let item_id = title_id(&data.item_ref);
    UserItemDataResponse {
        rating: data.personal_rating,
        played_percentage: None,
        unplayed_item_count: None,
        playback_position_ticks: playback_position_ms.unwrap_or(0).saturating_mul(10_000),
        play_count: data.play_count,
        is_favorite: data.is_favorite,
        likes: data.personal_rating.map(|rating| rating > 0.0),
        last_played_date: data.last_played_at_ms.and_then(timestamp_ms_to_rfc3339),
        played: data.played,
        key: data.item_ref,
        item_id,
    }
}

fn playback_position_ms_for_item_ref(
    state: &ApiState,
    actor: &ActorContext,
    item_ref: &str,
) -> std::result::Result<Option<u64>, Response> {
    let media_id = media_id_from_item_ref(item_ref);
    state
        .app
        .playback_bookmark(actor, media_id)
        .map(|bookmark| bookmark.map(|bookmark| bookmark.position_ms))
        .map_err(|error| {
            warn!(%error, item_ref, "failed to load jellyfin-compatible playback bookmark");
            StatusCode::FORBIDDEN.into_response()
        })
}

fn set_playback_position_ms_for_item_ref(
    state: &ApiState,
    action: &ActionContext,
    actor: &ActorContext,
    item_ref: &str,
    position_ms: u64,
    item_id: &str,
) -> std::result::Result<Option<u64>, Response> {
    let media_id = media_id_from_item_ref(item_ref);
    state
        .app
        .set_playback_bookmark_position_with_action(action, actor, media_id, position_ms)
        .map(|bookmark| bookmark.map(|bookmark| bookmark.position_ms))
        .map_err(|error| {
            warn!(%error, item_id, position_ms, "failed to update jellyfin-compatible playback position");
            StatusCode::FORBIDDEN.into_response()
        })
}

fn media_id_from_item_ref(item_ref: &str) -> &str {
    item_ref
        .split_once(':')
        .map(|(_, item_id)| item_id)
        .unwrap_or(item_ref)
}

fn jellyfin_ticks_to_ms(ticks: u64) -> u64 {
    ticks / 10_000
}

fn rating_from_likes(likes: bool) -> f64 {
    if likes { 1.0 } else { 0.0 }
}

fn timestamp_ms_to_rfc3339(timestamp_ms: u64) -> Option<String> {
    let timestamp_ms = i64::try_from(timestamp_ms).ok()?;
    DateTime::<Utc>::from_timestamp_millis(timestamp_ms)
        .map(|timestamp| timestamp.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn parse_jellyfin_date_played_ms(
    value: Option<&str>,
) -> std::result::Result<Option<u64>, Response> {
    let Some(value) = normalized_query_value(value) else {
        return Ok(None);
    };

    if let Ok(timestamp) = DateTime::parse_from_rfc3339(value) {
        return timestamp_millis_to_u64(timestamp.timestamp_millis()).map(Some);
    }
    if let Ok(timestamp) = DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f%:z") {
        return timestamp_millis_to_u64(timestamp.timestamp_millis()).map(Some);
    }
    if let Ok(timestamp) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f") {
        return timestamp_millis_to_u64(
            DateTime::<Utc>::from_naive_utc_and_offset(timestamp, Utc).timestamp_millis(),
        )
        .map(Some);
    }
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        && let Some(timestamp) = date.and_hms_opt(0, 0, 0)
    {
        return timestamp_millis_to_u64(
            DateTime::<Utc>::from_naive_utc_and_offset(timestamp, Utc).timestamp_millis(),
        )
        .map(Some);
    }

    Err(StatusCode::BAD_REQUEST.into_response())
}

fn timestamp_millis_to_u64(value: i64) -> std::result::Result<u64, Response> {
    u64::try_from(value).map_err(|_| StatusCode::BAD_REQUEST.into_response())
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

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn ensure_requested_user_is_actor(
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<(), Response> {
    if actor.user_id() == Some(user_id) {
        Ok(())
    } else if actor.is_authenticated() {
        Err(StatusCode::FORBIDDEN.into_response())
    } else {
        Err(StatusCode::UNAUTHORIZED.into_response())
    }
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
