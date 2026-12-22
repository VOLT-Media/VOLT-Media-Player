use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{
    MovieId, PlaybackDecisionId, PlaybackSessionId, StreamLeaseId, UserId,
};
use volt_model::playback::model::{
    EndPlaybackSessionInput, PlaybackAudioCodecSupport, PlaybackDecisionInput, PlaybackMethod,
    PlaybackProfile, PlaybackVideoCodecSupport, StartPlaybackInput,
};
use volt_model::playback::session::StreamDeliveryUrls;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

const TICKS_PER_MILLISECOND: i64 = 10_000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VideoStreamQuery {
    #[serde(alias = "Container")]
    container: Option<String>,
    #[serde(alias = "PlaySessionId")]
    play_session_id: Option<String>,
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
    #[serde(alias = "MaxStreamingBitrate")]
    max_streaming_bitrate: Option<i64>,
    #[serde(alias = "AudioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(alias = "SubtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(alias = "EnableDirectPlay")]
    enable_direct_play: Option<bool>,
    #[serde(alias = "EnableDirectStream")]
    enable_direct_stream: Option<bool>,
    #[serde(alias = "EnableTranscoding")]
    enable_transcoding: Option<bool>,
    #[serde(alias = "AllowVideoStreamCopy")]
    allow_video_stream_copy: Option<bool>,
    #[serde(alias = "AllowAudioStreamCopy")]
    allow_audio_stream_copy: Option<bool>,
    #[serde(alias = "MaxAudioChannels")]
    max_audio_channels: Option<i64>,
    #[serde(alias = "StartTimeTicks")]
    start_time_ticks: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveEncodingQuery {
    #[serde(alias = "DeviceId")]
    device_id: Option<String>,
    #[serde(alias = "PlaySessionId")]
    play_session_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdditionalPartsQuery {
    #[serde(alias = "UserId")]
    user_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AdditionalPartsResponse {
    items: Vec<AdditionalPartItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AdditionalPartItemResponse {}

#[derive(Debug, Clone, Copy)]
pub(crate) enum VideoRouteKind {
    Stream,
    MasterManifest,
    VariantManifest,
}

#[derive(Debug, Clone)]
pub(crate) enum HlsRouteKind {
    Playlist,
    Segment(String),
}

pub(crate) async fn video_additional_parts_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<AdditionalPartsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) =
        crate::items_compat::ensure_item_visible(&state, &actor, user_id, item_id.as_str())
    {
        return response;
    }

    (
        StatusCode::OK,
        Json(AdditionalPartsResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index: 0,
        }),
    )
        .into_response()
}

pub(crate) async fn video_stream_handler(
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
        VideoRouteKind::Stream,
    )
    .await
}

pub(crate) async fn video_stream_by_container_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, container)): AxumPath<(String, String)>,
    Query(mut query): Query<VideoStreamQuery>,
) -> Response {
    let container = container.trim();
    if container.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    query.container = Some(container.to_string());
    video_playback_response(
        state,
        headers,
        peer_addr,
        item_id,
        query,
        VideoRouteKind::Stream,
    )
    .await
}

pub(crate) async fn video_master_manifest_handler(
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

pub(crate) async fn video_variant_manifest_handler(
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

pub(crate) async fn video_named_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, stream_name)): AxumPath<(String, String)>,
    Query(mut query): Query<VideoStreamQuery>,
) -> Response {
    let route_kind = if stream_name.eq_ignore_ascii_case("master.m3u8")
        || stream_name.eq_ignore_ascii_case("live.m3u8")
    {
        VideoRouteKind::MasterManifest
    } else if stream_name.eq_ignore_ascii_case("main.m3u8") {
        VideoRouteKind::VariantManifest
    } else if let Some(container) = stream_name.strip_prefix("stream.") {
        query.container = Some(container.to_string());
        VideoRouteKind::Stream
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };

    video_playback_response(state, headers, peer_addr, item_id, query, route_kind).await
}

pub(crate) async fn video_hls_playlist_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, playlist_id)): AxumPath<(String, String)>,
    Query(query): Query<VideoStreamQuery>,
) -> Response {
    video_hls_response(
        state,
        headers,
        peer_addr,
        item_id,
        playlist_id,
        query,
        HlsRouteKind::Playlist,
    )
    .await
}

pub(crate) async fn video_hls_segment_handler(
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

pub(crate) async fn merge_versions_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let ids = match merge_version_ids(raw_query.as_deref()) {
        Ok(ids) => ids,
        Err(response) => return response,
    };

    match state.app.merge_movie_versions(&actor, &ids) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => (
            StatusCode::BAD_REQUEST,
            "Please supply at least two videos to merge.",
        )
            .into_response(),
        Err(error) => {
            warn!(%error, "failed to merge jellyfin-compatible video versions");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn delete_alternate_sources_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let movie_id = match item_id.parse::<MovieId>() {
        Ok(movie_id) => movie_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    match state.app.delete_alternate_movie_sources(&actor, movie_id) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to delete jellyfin-compatible alternate video sources");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn active_encodings_delete_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ActiveEncodingQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if query
        .device_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let playback_session_id = match required_playback_session_id(query.play_session_id.as_deref()) {
        Ok(playback_session_id) => playback_session_id,
        Err(response) => return response,
    };

    if let Err(error) = state.app.end_playback_session(
        &actor,
        &EndPlaybackSessionInput {
            playback_session_id,
            position_ms: 0,
        },
    ) {
        warn!(%error, %playback_session_id, "failed to stop jellyfin-compatible active encoding");
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn video_playback_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    item_id: String,
    query: VideoStreamQuery,
    route_kind: VideoRouteKind,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let url = match playback_delivery_url(&state, &actor, &item_id, &query, route_kind) {
        Ok(url) => url,
        Err(response) => return response,
    };
    Redirect::temporary(&url).into_response()
}

pub(crate) async fn video_hls_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    item_id: String,
    playlist_id: String,
    query: VideoStreamQuery,
    route_kind: HlsRouteKind,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let url = match hls_delivery_url(&state, &actor, &item_id, &playlist_id, &query, route_kind) {
        Ok(url) => url,
        Err(response) => return response,
    };
    Redirect::temporary(&url).into_response()
}

fn playback_delivery_url(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    query: &VideoStreamQuery,
    route_kind: VideoRouteKind,
) -> std::result::Result<String, Response> {
    if let Some(url) = existing_session_delivery_url(state, actor, item_id, query, route_kind)? {
        return Ok(url);
    }
    if let Some(url) = decision_session_delivery_url(state, actor, query, route_kind)? {
        return Ok(url);
    }
    new_session_delivery_url(state, actor, item_id, query, route_kind)
}

fn hls_delivery_url(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    playlist_id: &str,
    query: &VideoStreamQuery,
    route_kind: HlsRouteKind,
) -> std::result::Result<String, Response> {
    if !valid_hls_identity(playlist_id) || !route_kind.is_valid() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    let lease_id = if playlist_id.parse::<StreamLeaseId>().is_ok() {
        playlist_id.to_string()
    } else {
        let delivery_url = playback_delivery_url(
            state,
            actor,
            item_id,
            query,
            VideoRouteKind::VariantManifest,
        )?;
        lease_id_from_delivery_url(&delivery_url)
            .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?
    };

    route_kind
        .delivery_url(&lease_id)
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())
}

fn existing_session_delivery_url(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    query: &VideoStreamQuery,
    route_kind: VideoRouteKind,
) -> std::result::Result<Option<String>, Response> {
    let play_session_id = query
        .play_session_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let playback_session_id = match play_session_id {
        Some(play_session_id) => match play_session_id.parse::<PlaybackSessionId>() {
            Ok(playback_session_id) => Some(playback_session_id),
            Err(_) => return Ok(None),
        },
        None => None,
    };
    let sessions = state
        .app
        .active_playback_sessions(actor, playback_session_id.is_none(), None)
        .map_err(|error| {
            warn!(%error, ?play_session_id, "failed to load jellyfin-compatible playback sessions");
            StatusCode::BAD_REQUEST.into_response()
        })?;
    Ok(sessions
        .iter()
        .find(|session| {
            playback_session_id
                .map(|playback_session_id| session.session.id == playback_session_id)
                .unwrap_or(true)
                && session.session.item_id == item_id
                && route_kind.delivery_url(&session.delivery).is_some()
        })
        .and_then(|session| route_kind.delivery_url(&session.delivery)))
}

fn decision_session_delivery_url(
    state: &ApiState,
    actor: &ActorContext,
    query: &VideoStreamQuery,
    route_kind: VideoRouteKind,
) -> std::result::Result<Option<String>, Response> {
    let Some(play_session_id) = query
        .play_session_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let Ok(decision_id) = play_session_id.parse::<PlaybackDecisionId>() else {
        return Ok(None);
    };
    let input = StartPlaybackInput {
        decision_id,
        start_position_ms: optional_ticks_to_ms(query.start_time_ticks)?,
    };
    match state.app.start_playback(actor, &input) {
        Ok(payload) => Ok(route_kind.delivery_url(&payload.delivery)),
        Err(_) => Ok(None),
    }
}

fn new_session_delivery_url(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    query: &VideoStreamQuery,
    route_kind: VideoRouteKind,
) -> std::result::Result<String, Response> {
    let profile = playback_profile(query, route_kind.requires_hls())?;
    let decision = state
        .app
        .playback_decision(
            actor,
            &PlaybackDecisionInput {
                media_id: item_id.to_string(),
                media_source_id: state
                    .app
                    .version_of_item(item_id, query.media_source_id.as_deref()),
                playback_profile: profile,
                selected_audio_track_index: optional_u32(query.audio_stream_index)?,
                selected_subtitle_track_index: optional_u32(query.subtitle_stream_index)?,
            },
        )
        .map_err(|error| {
            warn!(%error, %item_id, "failed to resolve jellyfin-compatible video playback decision");
            StatusCode::NOT_FOUND.into_response()
        })?;
    if decision.recommended_method == PlaybackMethod::Unsupported {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let payload = state
        .app
        .start_playback(
            actor,
            &StartPlaybackInput {
                decision_id: decision.id,
                start_position_ms: optional_ticks_to_ms(query.start_time_ticks)?,
            },
        )
        .map_err(|error| {
            warn!(%error, %item_id, "failed to start jellyfin-compatible video playback");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })?;
    route_kind
        .delivery_url(&payload.delivery)
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())
}

impl HlsRouteKind {
    fn is_valid(&self) -> bool {
        match self {
            HlsRouteKind::Playlist => true,
            HlsRouteKind::Segment(segment_name) => valid_hls_identity(segment_name),
        }
    }

    fn delivery_url(&self, lease_id: &str) -> Option<String> {
        match self {
            HlsRouteKind::Playlist => Some(format!("/media/receivers/{lease_id}/variant.m3u8")),
            HlsRouteKind::Segment(segment_name) => {
                Some(format!("/media/receivers/{lease_id}/segments/{segment_name}"))
            }
        }
    }
}

impl VideoRouteKind {
    fn requires_hls(self) -> bool {
        matches!(
            self,
            VideoRouteKind::MasterManifest | VideoRouteKind::VariantManifest
        )
    }

    fn delivery_url(self, delivery: &StreamDeliveryUrls) -> Option<String> {
        match self {
            VideoRouteKind::Stream => delivery
                .file_url
                .as_ref()
                .or(delivery.master_manifest_url.as_ref())
                .cloned(),
            VideoRouteKind::MasterManifest => delivery.master_manifest_url.clone(),
            VideoRouteKind::VariantManifest => delivery
                .variant_manifest_url
                .as_ref()
                .or(delivery.master_manifest_url.as_ref())
                .cloned(),
        }
    }
}

fn lease_id_from_delivery_url(url: &str) -> Option<String> {
    let remainder = url.strip_prefix("/media/receivers/")?;
    let (lease_id, _) = remainder.split_once('/')?;
    lease_id
        .parse::<StreamLeaseId>()
        .is_ok()
        .then(|| lease_id.to_string())
}

fn playback_profile(
    query: &VideoStreamQuery,
    force_hls: bool,
) -> std::result::Result<PlaybackProfile, Response> {
    let enable_direct_play = query.enable_direct_play.unwrap_or(true) && !force_hls;
    let enable_direct_stream = query.enable_direct_stream.unwrap_or(true);
    let enable_transcoding = query.enable_transcoding.unwrap_or(true);
    let allow_video_stream_copy = query.allow_video_stream_copy.unwrap_or(true);
    let allow_audio_stream_copy = query.allow_audio_stream_copy.unwrap_or(true);
    let max_audio_channels = optional_u32(query.max_audio_channels)?;
    let max_streaming_bitrate = optional_u64(query.max_streaming_bitrate)?;

    Ok(PlaybackProfile {
        browser_family: volt_server_core::playback::service::JELLYFIN_FAMILY.to_string(),
        browser_version: None,
        supported_direct_play_containers: if !force_hls
            && (enable_direct_play || enable_direct_stream)
        {
            [
                query.container.as_deref().unwrap_or_default(),
                "mp4",
                "mkv",
                "matroska",
                "mov",
                "webm",
                "mp3",
                "flac",
                "aac",
                "m4a",
            ]
            .into_iter()
            .filter(|container| !container.is_empty())
            .map(str::to_string)
            .collect()
        } else {
            Vec::new()
        },
        supported_video_codecs: if allow_video_stream_copy {
            ["h264", "hevc", "av1", "vp9", "mpeg4"]
                .into_iter()
                .map(|codec| PlaybackVideoCodecSupport {
                    codec: codec.to_string(),
                    profiles: Vec::new(),
                    max_level: None,
                })
                .collect()
        } else {
            Vec::new()
        },
        supported_audio_codecs: if allow_audio_stream_copy {
            ["aac", "mp3", "flac", "opus", "vorbis", "ac3", "eac3"]
                .into_iter()
                .map(|codec| PlaybackAudioCodecSupport {
                    codec: codec.to_string(),
                    max_channels: max_audio_channels,
                    max_bitrate_bps: None,
                    max_sample_rate_hz: None,
                    max_bit_depth: None,
                })
                .collect()
        } else {
            Vec::new()
        },
        supports_native_hls: Some(enable_direct_stream || enable_transcoding),
        supports_managed_hls: Some(enable_transcoding),
        supports_playback_rate: Some(true),
        supports_picture_in_picture: Some(false),
        supports_air_play: Some(false),
        supports_native_audio_tracks: Some(true),
        supports_text_subtitles: true,
        supports_image_subtitles: enable_transcoding,
        supports_hdr: true,
        supports_dolby_vision: true,
        supported_dolby_vision_profiles: Vec::new(),
        max_width: None,
        max_height: None,
        max_video_bit_depth: None,
        max_video_frame_rate_millifps: None,
        max_video_ref_frames: None,
        supports_interlaced_video: Some(true),
        supports_video_rotation: Some(true),
        supports_anamorphic_video: Some(true),
        max_bitrate_bps: max_streaming_bitrate,
        bandwidth_hint_bps: max_streaming_bitrate,
        supports_hls_fmp4: enable_transcoding || enable_direct_stream,
    })
}

fn optional_u32(value: Option<i64>) -> std::result::Result<Option<u32>, Response> {
    value
        .map(|value| u32::try_from(value).map_err(|_| StatusCode::BAD_REQUEST.into_response()))
        .transpose()
}

fn optional_u64(value: Option<i64>) -> std::result::Result<Option<u64>, Response> {
    value
        .map(|value| u64::try_from(value).map_err(|_| StatusCode::BAD_REQUEST.into_response()))
        .transpose()
}

fn optional_ticks_to_ms(value: Option<i64>) -> std::result::Result<Option<u64>, Response> {
    value
        .map(|value| {
            if value < 0 {
                return Err(StatusCode::BAD_REQUEST.into_response());
            }
            Ok(u64::try_from(value / TICKS_PER_MILLISECOND).unwrap_or_default())
        })
        .transpose()
}

fn required_playback_session_id(
    value: Option<&str>,
) -> std::result::Result<PlaybackSessionId, Response> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    value
        .parse()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn merge_version_ids(raw_query: Option<&str>) -> std::result::Result<Vec<MovieId>, Response> {
    let Some(raw_query) = raw_query else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    let mut ids = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case("ids") {
            continue;
        }
        for value in value.split(',') {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            ids.push(
                value
                    .parse::<MovieId>()
                    .map_err(|_| StatusCode::BAD_REQUEST.into_response())?,
            );
        }
    }
    if ids.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    Ok(ids)
}

fn valid_hls_identity(value: &str) -> bool {
    !value.is_empty() && !value.contains('/') && !value.contains('\\') && !value.contains("..")
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = authenticated_actor(state, headers, peer_addr)?;
    if actor.is_admin() {
        Ok(actor)
    } else {
        Err(StatusCode::FORBIDDEN.into_response())
    }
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

fn requested_user_id(
    actor: &ActorContext,
    raw_user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match raw_user_id
        .map(str::trim)
        .filter(|user_id| !user_id.is_empty())
    {
        Some(user_id) => user_id
            .parse()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response()),
    }
}
