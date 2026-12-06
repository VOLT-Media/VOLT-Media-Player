use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::schema::ApiState;

use super::{
    ItemResponse, ItemsQuery, authenticated_actor, empty_items_response, ensure_item_visible,
    requested_user_id,
};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ThemeMediaResponse {
    items: Vec<ItemResponse>,
    total_record_count: u64,
    start_index: u64,
    owner_id: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct AllThemeMediaResponse {
    theme_videos_result: ThemeMediaResponse,
    theme_songs_result: ThemeMediaResponse,
    soundtrack_songs_result: ThemeMediaResponse,
}

#[derive(Debug, Clone, Copy)]
enum EmptyCompanionKind {
    Items,
    Array,
    Theme,
    AllTheme,
}

pub(crate) async fn intros_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Items,
    )
}

pub(crate) async fn legacy_intros_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let query = ItemsQuery {
        user_id: Some(user_id),
        ..ItemsQuery::default()
    };
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Items,
    )
}

pub(crate) async fn local_trailers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Array,
    )
}

pub(crate) async fn legacy_local_trailers_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let query = ItemsQuery {
        user_id: Some(user_id),
        ..ItemsQuery::default()
    };
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Array,
    )
}

pub(crate) async fn special_features_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Array,
    )
}

pub(crate) async fn legacy_special_features_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
) -> Response {
    let query = ItemsQuery {
        user_id: Some(user_id),
        ..ItemsQuery::default()
    };
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Array,
    )
}

pub(crate) async fn theme_songs_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Theme,
    )
}

pub(crate) async fn theme_videos_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::Theme,
    )
}

pub(crate) async fn theme_media_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    empty_item_companion_response(
        state,
        headers,
        peer_addr,
        query,
        item_id,
        EmptyCompanionKind::AllTheme,
    )
}

fn empty_item_companion_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    query: ItemsQuery,
    item_id: String,
    kind: EmptyCompanionKind,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = ensure_item_visible(&state, &actor, user_id, item_id.as_str()) {
        return response;
    }

    match kind {
        EmptyCompanionKind::Items => empty_items_response(0),
        EmptyCompanionKind::Array => {
            (StatusCode::OK, Json(Vec::<ItemResponse>::new())).into_response()
        }
        EmptyCompanionKind::Theme => {
            (StatusCode::OK, Json(empty_theme_media_response(item_id))).into_response()
        }
        EmptyCompanionKind::AllTheme => {
            let theme_videos_result = empty_theme_media_response(item_id.clone());
            let theme_songs_result = empty_theme_media_response(item_id.clone());
            let soundtrack_songs_result =
                empty_theme_media_response("00000000-0000-0000-0000-000000000000".to_string());
            (
                StatusCode::OK,
                Json(AllThemeMediaResponse {
                    theme_videos_result,
                    theme_songs_result,
                    soundtrack_songs_result,
                }),
            )
                .into_response()
        }
    }
}

fn empty_theme_media_response(owner_id: String) -> ThemeMediaResponse {
    ThemeMediaResponse {
        items: Vec::new(),
        total_record_count: 0,
        start_index: 0,
        owner_id,
    }
}
