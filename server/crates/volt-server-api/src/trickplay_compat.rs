use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::header::{AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio_util::io::ReaderStream;
use tracing::warn;
use volt_model::identity::ids::MediaSourceId;
use volt_server_core::artifacts::model::TrickplayArtifactRecord;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrickplayQuery {
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
    #[serde(alias = "ApiKey")]
    api_key: Option<String>,
}

struct TrickplayAuth {
    actor: ActorContext,
    access_token: String,
}

pub(crate) async fn trickplay_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, width)): AxumPath<(String, u32)>,
    Query(query): Query<TrickplayQuery>,
) -> Response {
    if width == 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let auth = match authenticated_actor(&state, &headers, peer_addr, &query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let media_source_id = match parse_media_source_id(query.media_source_id.as_deref()) {
        Ok(media_source_id) => media_source_id,
        Err(response) => return response,
    };

    match state
        .app
        .trickplay_artifact(&auth.actor, &item_id, media_source_id, width)
    {
        Ok(Some(record)) if record.thumbnail_count > 0 && record.tile_count > 0 => (
            StatusCode::OK,
            [(CONTENT_TYPE, "application/vnd.apple.mpegurl")],
            trickplay_playlist(&record, &auth.access_token),
        )
            .into_response(),
        Ok(_) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, width, "failed to resolve jellyfin-compatible trickplay playlist");
            forbidden_response(error.to_string())
        }
    }
}

pub(crate) async fn trickplay_tile_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, width, tile_name)): AxumPath<(String, u32, String)>,
    Query(query): Query<TrickplayQuery>,
) -> Response {
    trickplay_tile_response(state, headers, peer_addr, item_id, width, tile_name, query).await
}

async fn trickplay_tile_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    item_id: String,
    width: u32,
    tile_name: String,
    query: TrickplayQuery,
) -> Response {
    if width == 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let index = match parse_tile_index(&tile_name) {
        Some(index) => index,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let auth = match authenticated_actor(&state, &headers, peer_addr, &query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let media_source_id = match parse_media_source_id(query.media_source_id.as_deref()) {
        Ok(media_source_id) => media_source_id,
        Err(response) => return response,
    };

    let path = match state.app.trickplay_tile_path(
        &auth.actor,
        &item_id,
        media_source_id,
        width,
        index,
    ) {
        Ok(Some(path)) => path,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, width, index, "failed to resolve jellyfin-compatible trickplay tile");
            return forbidden_response(error.to_string());
        }
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "image/jpeg"),
            (CONTENT_DISPOSITION, "attachment"),
        ],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response()
}

fn trickplay_playlist(record: &TrickplayArtifactRecord, access_token: &str) -> String {
    let thumbnails_per_tile = record.tile_width.saturating_mul(record.tile_height).max(1);
    let thumbnail_duration = decimal_seconds(record.interval_ms);
    let thumbnail_duration_secs = record.interval_ms as f64 / 1000.0;
    let mut lines = vec![
        "#EXTM3U".to_string(),
        format!("#EXT-X-TARGETDURATION:{}", record.tile_count),
        "#EXT-X-VERSION:7".to_string(),
        "#EXT-X-MEDIA-SEQUENCE:1".to_string(),
        "#EXT-X-PLAYLIST-TYPE:VOD".to_string(),
        "#EXT-X-IMAGES-ONLY".to_string(),
    ];

    for index in 0..record.tile_count {
        let consumed = index.saturating_mul(thumbnails_per_tile);
        let remaining = record.thumbnail_count.saturating_sub(consumed);
        let tile_thumbnail_count = remaining.min(thumbnails_per_tile).max(1);
        let inf_duration = decimal_float(thumbnail_duration_secs * f64::from(tile_thumbnail_count));
        lines.push(format!("#EXTINF:{inf_duration},"));
        lines.push(format!(
            "#EXT-X-TILES:RESOLUTION={}x{},LAYOUT={}x{},DURATION={}",
            record.width, record.height, record.tile_width, record.tile_height, thumbnail_duration
        ));
        lines.push(format!(
            "{index}.jpg?MediaSourceId={}&ApiKey={}",
            record.media_source_id, access_token
        ));
    }
    lines.push("#EXT-X-ENDLIST".to_string());
    lines.join("\n") + "\n"
}

fn parse_media_source_id(
    value: Option<&str>,
) -> std::result::Result<Option<MediaSourceId>, Response> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<MediaSourceId>()
                .map(Some)
                .map_err(|_| StatusCode::BAD_REQUEST.into_response())
        })
        .unwrap_or(Ok(None))
}

fn parse_tile_index(tile_name: &str) -> Option<u32> {
    tile_name.strip_suffix(".jpg")?.parse::<u32>().ok()
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    query: &TrickplayQuery,
) -> std::result::Result<TrickplayAuth, Response> {
    let Some(access_token) = bearer_token(headers)
        .map(ToString::to_string)
        .or_else(|| query.api_key.clone())
    else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    let request_is_remote = is_remote_request(peer_addr);
    let actor = state
        .app
        .authenticate_access_token(&access_token, request_is_remote)
        .map_err(|error| forbidden_response(error.to_string()))?;
    Ok(TrickplayAuth {
        actor,
        access_token,
    })
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn decimal_seconds(value_ms: u64) -> String {
    if value_ms % 1000 == 0 {
        return (value_ms / 1000).to_string();
    }
    decimal_float(value_ms as f64 / 1000.0)
}

fn decimal_float(value: f64) -> String {
    format!("{value:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn forbidden_response(message: String) -> Response {
    (StatusCode::FORBIDDEN, message).into_response()
}
