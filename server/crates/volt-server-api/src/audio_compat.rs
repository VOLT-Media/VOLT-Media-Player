use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;

use crate::item_download_compat::{DownloadDisposition, ItemSourceAccess, item_download_response};
use crate::schema::ApiState;
use crate::videos_compat::{
    HlsRouteKind, VideoRouteKind, VideoStreamQuery, video_hls_response, video_playback_response,
};

pub(crate) async fn audio_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    item_download_response(
        state,
        headers,
        peer_addr,
        item_id,
        ItemSourceAccess::Playback,
        DownloadDisposition::Inline,
    )
    .await
}

pub(crate) async fn audio_container_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, _container)): AxumPath<(String, String)>,
) -> Response {
    item_download_response(
        state,
        headers,
        peer_addr,
        item_id,
        ItemSourceAccess::Playback,
        DownloadDisposition::Inline,
    )
    .await
}

pub(crate) async fn audio_master_hls_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_playback_response(
        state,
        headers,
        peer_addr,
        item_id,
        query,
        VideoRouteKind::MasterManifest,
    )
    .await
}

pub(crate) async fn audio_variant_hls_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_playback_response(
        state,
        headers,
        peer_addr,
        item_id,
        query,
        VideoRouteKind::VariantManifest,
    )
    .await
}

pub(crate) async fn audio_hls_segment_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, playlist_id, segment_name)): AxumPath<(String, String, String)>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_hls_response(
        state,
        headers,
        peer_addr,
        item_id,
        playlist_id,
        query,
        HlsRouteKind::Segment(segment_name),
    )
    .await
}

pub(crate) async fn legacy_audio_hls_mp3_segment_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, segment_id)): AxumPath<(String, String)>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_hls_response(
        state,
        headers,
        peer_addr,
        item_id,
        segment_id,
        query,
        HlsRouteKind::Segment("stream.mp3".to_string()),
    )
    .await
}

pub(crate) async fn legacy_audio_hls_aac_segment_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, segment_id)): AxumPath<(String, String)>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_hls_response(
        state,
        headers,
        peer_addr,
        item_id,
        segment_id,
        query,
        HlsRouteKind::Segment("stream.aac".to_string()),
    )
    .await
}
