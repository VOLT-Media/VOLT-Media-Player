use axum::Json;
use axum::body::Body;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::PlaybackSessionId;
use volt_model::library::{MediaSourceSummary, MediaSourceTechnicalDetails};
use volt_model::playback::model::{
    EndPlaybackSessionInput, PlaybackAudioCodecSupport, PlaybackAudioTrackOption, PlaybackDecision,
    PlaybackDecisionInput, PlaybackMethod, PlaybackProfile, PlaybackSubtitleTrackOption,
    PlaybackVideoCodecSupport, StartPlaybackInput,
};
use volt_model::playback::session::PlaybackStartPayload;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{access_token, ApiState, is_away_from_home, request_actor};

mod device_profile;

use device_profile::ClientDeviceProfile;

const TICKS_PER_MILLISECOND: i64 = 10_000;
const TICKS_PER_MILLISECOND_U64: u64 = 10_000;
const DEFAULT_BITRATE_TEST_SIZE_BYTES: usize = 102_400;
const MAX_BITRATE_TEST_SIZE_BYTES: usize = 100_000_000;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct BitrateTestQuery {
    size: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaybackInfoQuery {
    #[serde(alias = "MaxStreamingBitrate")]
    max_streaming_bitrate: Option<i64>,
    #[serde(alias = "AudioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(alias = "SubtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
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
pub(crate) struct PlaybackInfoBody {
    #[serde(alias = "MaxStreamingBitrate")]
    max_streaming_bitrate: Option<i64>,
    #[serde(alias = "AudioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(alias = "SubtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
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
    #[serde(alias = "DeviceProfile")]
    device_profile: Option<ClientDeviceProfile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenLiveStreamQuery {
    #[serde(alias = "ItemId")]
    item_id: Option<String>,
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
    #[serde(alias = "OpenToken")]
    open_token: Option<String>,
    #[serde(alias = "PlaySessionId")]
    play_session_id: Option<String>,
    #[serde(alias = "MaxStreamingBitrate")]
    max_streaming_bitrate: Option<i64>,
    #[serde(alias = "AudioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(alias = "SubtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(alias = "MaxAudioChannels")]
    max_audio_channels: Option<i64>,
    #[serde(alias = "StartTimeTicks")]
    start_time_ticks: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenLiveStreamBody {
    #[serde(alias = "ItemId")]
    item_id: Option<String>,
    #[serde(alias = "MediaSourceId")]
    media_source_id: Option<String>,
    #[serde(alias = "OpenToken")]
    open_token: Option<String>,
    #[serde(alias = "PlaySessionId")]
    play_session_id: Option<String>,
    #[serde(alias = "MaxStreamingBitrate")]
    max_streaming_bitrate: Option<i64>,
    #[serde(alias = "AudioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(alias = "SubtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(alias = "MaxAudioChannels")]
    max_audio_channels: Option<i64>,
    #[serde(alias = "StartTimeTicks")]
    start_time_ticks: Option<i64>,
    #[serde(alias = "DeviceProfile")]
    device_profile: Option<ClientDeviceProfile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloseLiveStreamQuery {
    #[serde(alias = "LiveStreamId")]
    live_stream_id: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackInfoResponse {
    media_sources: Vec<MediaSourceInfoResponse>,
    play_session_id: String,
    error_code: Option<&'static str>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LiveStreamResponse {
    media_source: MediaSourceInfoResponse,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaSourceInfoResponse {
    protocol: &'static str,
    id: String,
    path: Option<String>,
    name: String,
    #[serde(rename = "Type")]
    source_type: &'static str,
    container: Option<String>,
    size: Option<u64>,
    is_remote: bool,
    #[serde(rename = "ETag")]
    e_tag: Option<String>,
    run_time_ticks: Option<i64>,
    read_at_native_framerate: bool,
    supports_transcoding: bool,
    supports_direct_stream: bool,
    supports_direct_play: bool,
    is_infinite_stream: bool,
    use_most_compatible_transcoding_profile: bool,
    requires_opening: bool,
    open_token: Option<String>,
    requires_closing: bool,
    live_stream_id: Option<String>,
    requires_looping: bool,
    supports_probing: bool,
    video_type: Option<&'static str>,
    media_streams: Vec<serde_json::Value>,
    media_attachments: Vec<serde_json::Value>,
    formats: Vec<String>,
    bitrate: Option<u64>,
    required_http_headers: BTreeMap<String, String>,
    default_audio_stream_index: Option<u32>,
    default_subtitle_stream_index: Option<u32>,
    transcoding_url: Option<String>,
    transcoding_container: Option<String>,
    transcoding_sub_protocol: Option<&'static str>,
    has_segments: bool,
}

#[derive(Default)]
struct EffectivePlaybackInfo {
    device_profile: Option<ClientDeviceProfile>,
    max_streaming_bitrate: Option<u64>,
    audio_stream_index: Option<u32>,
    subtitle_stream_index: Option<u32>,
    media_source_id: Option<String>,
    enable_direct_play: bool,
    enable_direct_stream: bool,
    enable_transcoding: bool,
    allow_video_stream_copy: bool,
    allow_audio_stream_copy: bool,
    max_audio_channels: Option<u32>,
    start_position_ms: Option<u64>,
}

pub(crate) async fn playback_info_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<PlaybackInfoQuery>,
) -> Response {
    playback_info_response(state, headers, peer_addr, item_id, query, None).await
}

pub(crate) async fn playback_info_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<PlaybackInfoQuery>,
    body: Bytes,
) -> Response {
    let body = match playback_info_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    playback_info_response(state, headers, peer_addr, item_id, query, body).await
}

pub(crate) async fn open_live_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<OpenLiveStreamQuery>,
    body: Bytes,
) -> Response {
    let body = match open_live_stream_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    open_live_stream_response(state, headers, peer_addr, query, body).await
}

pub(crate) async fn close_live_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<CloseLiveStreamQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(live_stream_id) = query
        .live_stream_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Ok(playback_session_id) = live_stream_id.parse::<PlaybackSessionId>() {
        let input = EndPlaybackSessionInput {
            playback_session_id,
            position_ms: 0,
        };
        if let Err(error) = state.app.end_playback_session(&actor, &input) {
            warn!(
                %error,
                live_stream_id,
                "failed to close jellyfin-compatible live stream"
            );
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn bitrate_test_handler(
    State(state): State<ApiState>,
    Query(query): Query<BitrateTestQuery>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let size = query.size.unwrap_or(DEFAULT_BITRATE_TEST_SIZE_BYTES);
    if !(1..=MAX_BITRATE_TEST_SIZE_BYTES).contains(&size) {
        return (
            StatusCode::BAD_REQUEST,
            format!("size must be between 1 and {MAX_BITRATE_TEST_SIZE_BYTES} bytes"),
        )
            .into_response();
    }

    let content_length = match HeaderValue::from_str(&size.to_string()) {
        Ok(value) => value,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    // Stream the payload in small chunks, and only run a few tests at once, so
    // repeated requests cannot pin large buffers in server memory.
    static BITRATE_TESTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_BITRATE_TESTS)));
    let Ok(permit) = BITRATE_TESTS.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    const CHUNK: usize = 64 * 1024;
    let chunks = size.div_ceil(CHUNK);
    let body = tokio_stream::StreamExt::map(tokio_stream::iter(0..chunks), move |index| {
        let _held = &permit;
        let length = CHUNK.min(size - index * CHUNK);
        Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(random_bitrate_test_bytes(
            length,
            index as u64,
        )))
    });
    let mut response = Body::from_stream(body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(CONTENT_LENGTH, content_length);
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn playback_info_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    item_id: String,
    query: PlaybackInfoQuery,
    body: Option<PlaybackInfoBody>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let options = match effective_playback_info(query, body) {
        Ok(options) => options,
        Err(response) => return response,
    };
    let decision_input = PlaybackDecisionInput {
        media_source_id: state
            .app
            .version_of_item(&item_id, options.media_source_id.as_deref()),
        media_id: item_id.clone(),
        playback_profile: playback_profile(&options),
        selected_audio_track_index: options.audio_stream_index,
        selected_subtitle_track_index: options.subtitle_stream_index,
    };

    let decision = match state.app.playback_decision(&actor, &decision_input) {
        Ok(decision) => decision,
        Err(error) => {
            warn!(%error, %item_id, "failed to resolve jellyfin-compatible playback info");
            return StatusCode::NOT_FOUND.into_response();
        }
    };

    let payload = if decision.recommended_method == PlaybackMethod::Unsupported {
        None
    } else {
        match state.app.start_playback(
            &actor,
            &StartPlaybackInput {
                decision_id: decision.id.clone(),
                start_position_ms: options.start_position_ms,
            },
        ) {
            Ok(payload) => Some(payload),
            Err(error) => {
                warn!(%error, %item_id, "failed to start jellyfin-compatible playback info session");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    };

    let media_source = decision.media_source.as_ref().and_then(|source| {
        match state
            .app
            .playback_media_source(&actor, source.media_source_id)
        {
            Ok(Some(source)) => Some(source),
            Ok(None) => None,
            Err(error) => {
                warn!(
                    %error,
                    media_source_id = %source.media_source_id,
                    "failed to load selected jellyfin-compatible playback media source"
                );
                None
            }
        }
    });

    (
        StatusCode::OK,
        Json(playback_info(
            decision,
            options,
            payload,
            media_source,
            access_token(&headers).as_deref(),
            state.app.may_see_file_locations(&actor),
        )),
    )
        .into_response()
}

async fn open_live_stream_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    query: OpenLiveStreamQuery,
    body: Option<OpenLiveStreamBody>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let body = body.unwrap_or_default();
    let Some(item_id) = query
        .item_id
        .as_deref()
        .or(body.item_id.as_deref())
        .map(str::trim)
        .filter(|item_id| !item_id.is_empty())
        .map(str::to_string)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let requested_play_session_id = query
        .play_session_id
        .as_deref()
        .or(body.play_session_id.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if requested_play_session_id
        .as_deref()
        .is_some_and(|play_session_id| play_session_id.parse::<PlaybackSessionId>().is_err())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let open_token = query
        .open_token
        .as_deref()
        .or(body.open_token.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| requested_play_session_id.clone());
    let options = match effective_live_stream_info(&query, &body) {
        Ok(options) => options,
        Err(response) => return response,
    };
    let decision_input = PlaybackDecisionInput {
        media_source_id: state
            .app
            .version_of_item(&item_id, options.media_source_id.as_deref()),
        media_id: item_id.clone(),
        playback_profile: playback_profile(&options),
        selected_audio_track_index: options.audio_stream_index,
        selected_subtitle_track_index: options.subtitle_stream_index,
    };

    let decision = match state.app.playback_decision(&actor, &decision_input) {
        Ok(decision) if decision.recommended_method != PlaybackMethod::Unsupported => decision,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to resolve jellyfin-compatible live stream");
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    let (payload, live_stream_id) = match requested_play_session_id {
        Some(play_session_id) => (None, play_session_id),
        None => {
            let payload = match state.app.start_playback(
                &actor,
                &StartPlaybackInput {
                    decision_id: decision.id.clone(),
                    start_position_ms: options.start_position_ms,
                },
            ) {
                Ok(payload) => payload,
                Err(error) => {
                    warn!(%error, %item_id, "failed to start jellyfin-compatible live stream");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            let live_stream_id = payload.session.id.to_string();
            (Some(payload), live_stream_id)
        }
    };
    let media_source = decision.media_source.as_ref().and_then(|source| {
        match state
            .app
            .playback_media_source(&actor, source.media_source_id)
        {
            Ok(Some(source)) => Some(source),
            Ok(None) => None,
            Err(error) => {
                warn!(
                    %error,
                    media_source_id = %source.media_source_id,
                    "failed to load selected jellyfin-compatible live stream media source"
                );
                None
            }
        }
    });
    let mut media_source = playback_info(
        decision,
        options,
        payload,
        media_source,
        access_token(&headers).as_deref(),
        state.app.may_see_file_locations(&actor),
    )
    .media_sources;
    let Some(mut media_source) = media_source.pop() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    media_source.open_token = open_token;
    media_source.live_stream_id = Some(live_stream_id);

    (StatusCode::OK, Json(LiveStreamResponse { media_source })).into_response()
}

fn playback_info_body(body: &[u8]) -> std::result::Result<Option<PlaybackInfoBody>, Response> {
    if body.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(body)
        .map(Some)
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn open_live_stream_body(body: &[u8]) -> std::result::Result<Option<OpenLiveStreamBody>, Response> {
    if body.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(body)
        .map(Some)
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn playback_info(
    decision: PlaybackDecision,
    options: EffectivePlaybackInfo,
    payload: Option<PlaybackStartPayload>,
    media_source: Option<MediaSourceSummary>,
    token: Option<&str>,
    show_file_details: bool,
) -> PlaybackInfoResponse {
    let technical_details = media_source
        .as_ref()
        .and_then(|source| source.technical_details.as_ref());
    let source_id = options.media_source_id.clone().unwrap_or_else(|| {
        decision
            .media_source
            .as_ref()
            .map(|source| source.media_source_id.to_string())
            .unwrap_or_else(|| decision.media_id.clone())
    });
    let source_name = decision
        .media_source
        .as_ref()
        .map(|source| source.display_name.clone())
        .unwrap_or_else(|| "Default".to_string());
    let supports_direct_play =
        options.enable_direct_play && decision.recommended_method == PlaybackMethod::DirectFile;
    // Apps ask for the file itself when this is set, so a file that has to be repackaged
    // counts as transcoding, as it does on Jellyfin.
    let supports_direct_stream = options.enable_direct_stream
        && decision.recommended_method == PlaybackMethod::DirectFile;
    let supports_transcoding = match decision.recommended_method {
        PlaybackMethod::HlsRemux => options.enable_direct_stream || options.enable_transcoding,
        PlaybackMethod::HlsTranscode => options.enable_transcoding,
        _ => false,
    };
    let play_session_id = payload
        .as_ref()
        .map(|payload| payload.session.id.to_string())
        .unwrap_or_else(|| decision.id.to_string());
    let hls_transcoding_url = payload.as_ref().and_then(|_| {
        matches!(
            decision.recommended_method,
            PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
        )
        .then(|| jellyfin_hls_url(&decision.media_id, &source_id, &play_session_id, token, &options))
    });
    let media_streams = media_streams(&decision, payload.as_ref(), technical_details);

    PlaybackInfoResponse {
        media_sources: vec![MediaSourceInfoResponse {
            protocol: "File",
            id: source_id,
            path: media_source.as_ref().map(|source| {
                if show_file_details {
                    source.path.clone()
                } else {
                    // Apps read the name and the kind of file from this.
                    source.path.rsplit(['/', '\\']).next().unwrap_or_default().to_string()
                }
            }),
            name: source_name,
            source_type: "Default",
            container: technical_details
                .and_then(|details| details.container.as_deref())
                .map(container_extension),
            size: media_source
                .as_ref()
                .filter(|_| show_file_details)
                .map(|source| source.file_size_bytes),
            is_remote: false,
            // The signature itself holds the size of the file.
            e_tag: media_source.as_ref().map(|source| {
                if show_file_details {
                    source.source_signature_value.clone()
                } else {
                    crate::images_compat::image_tag(&source.source_signature_value)
                }
            }),
            run_time_ticks: technical_details.and_then(|details| {
                details
                    .duration_ms
                    .and_then(|duration_ms| i64::try_from(duration_ms).ok())
                    .map(|duration_ms| duration_ms.saturating_mul(TICKS_PER_MILLISECOND))
            }),
            read_at_native_framerate: false,
            supports_transcoding,
            supports_direct_stream,
            supports_direct_play,
            is_infinite_stream: false,
            use_most_compatible_transcoding_profile: false,
            requires_opening: false,
            open_token: None,
            requires_closing: false,
            live_stream_id: None,
            requires_looping: false,
            supports_probing: true,
            video_type: technical_details.and(Some("VideoFile")),
            media_streams,
            media_attachments: Vec::new(),
            formats: Vec::new(),
            bitrate: technical_details.and_then(|details| details.bitrate_bps),
            required_http_headers: BTreeMap::new(),
            default_audio_stream_index: options.audio_stream_index,
            default_subtitle_stream_index: options.subtitle_stream_index,
            transcoding_url: hls_transcoding_url,
            transcoding_container: matches!(
                decision.recommended_method,
                PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
            )
            .then(|| "mp4".to_string()),
            transcoding_sub_protocol: matches!(
                decision.recommended_method,
                PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
            )
            .then_some("hls"),
            has_segments: false,
        }],
        play_session_id,
        error_code: (decision.recommended_method == PlaybackMethod::Unsupported)
            .then_some("NotAllowed"),
    }
}

fn media_streams(
    decision: &PlaybackDecision,
    payload: Option<&PlaybackStartPayload>,
    technical_details: Option<&MediaSourceTechnicalDetails>,
) -> Vec<serde_json::Value> {
    let subtitle_tracks = payload
        .map(|payload| payload.subtitle_tracks.as_slice())
        .unwrap_or(decision.subtitle_tracks.as_slice());
    let mut streams = Vec::with_capacity(
        decision
            .audio_tracks
            .len()
            .saturating_add(subtitle_tracks.len())
            .saturating_add(usize::from(technical_details.is_some())),
    );
    if let Some(technical_details) = technical_details {
        streams.push(video_stream(technical_details));
    }
    streams.extend(decision.audio_tracks.iter().map(audio_stream));
    streams.extend(subtitle_tracks.iter().map(subtitle_stream));
    streams
}

/// Apps compare this with the file extensions in their own profile.
fn container_extension(container: &str) -> String {
    if container.eq_ignore_ascii_case("matroska") {
        "mkv".to_string()
    } else {
        container.to_string()
    }
}

fn video_range(details: &MediaSourceTechnicalDetails) -> (&'static str, &'static str) {
    if details.video_dovi_profile.is_some() {
        return ("HDR", "DOVI");
    }
    match details.video_color_range_type.as_deref() {
        Some("hdr10") => ("HDR", "HDR10"),
        Some("hdr10_plus") => ("HDR", "HDR10Plus"),
        Some("hlg") => ("HDR", "HLG"),
        Some("sdr") => ("SDR", "SDR"),
        _ => ("Unknown", "Unknown"),
    }
}

fn video_stream(details: &MediaSourceTechnicalDetails) -> serde_json::Value {
    let (video_range, video_range_type) = video_range(details);
    let level = details
        .video_level
        .as_deref()
        .and_then(|level| level.trim().parse::<f64>().ok());
    serde_json::json!({
        "Type": "Video",
        "Index": 0,
        "Codec": details.video_codec,
        "Profile": details.video_profile,
        "Level": level,
        "Width": details.width,
        "Height": details.height,
        "AverageFrameRate": details.frame_rate,
        "RealFrameRate": details.frame_rate,
        "BitRate": details.bitrate_bps,
        "BitDepth": details.video_bit_depth,
        "RefFrames": details.video_ref_frames,
        "IsInterlaced": details.video_is_interlaced,
        "Rotation": details.video_rotation_degrees,
        "AspectRatio": details.video_display_aspect_ratio,
        "IsAnamorphic": details.video_is_anamorphic,
        "ColorRange": details.video_color_range,
        "ColorSpace": details.video_color_space,
        "ColorTransfer": details.video_color_transfer,
        "ColorPrimaries": details.video_color_primaries,
        "VideoRange": video_range,
        "VideoRangeType": video_range_type,
        "DvProfile": details.video_dovi_profile,
        "DvLevel": details.video_dovi_level,
        "DvBlSignalCompatibilityId": details.video_dovi_bl_signal_compatibility_id,
    })
}

fn audio_stream(track: &PlaybackAudioTrackOption) -> serde_json::Value {
    serde_json::json!({
        "Type": "Audio",
        "Index": track.stream_index,
        "Codec": track.codec,
        "Profile": track.profile,
        "Language": track.language,
        "DisplayTitle": track.title.as_deref().unwrap_or_else(|| track.language.as_deref().unwrap_or("Audio")),
        "Title": track.title,
        "IsDefault": track.is_default,
        "Channels": track.channels,
        "BitRate": track.bitrate_bps,
        "SampleRate": track.sample_rate_hz,
        "BitDepth": track.bit_depth,
        "ChannelLayout": track.channel_layout,
    })
}

fn subtitle_stream(track: &PlaybackSubtitleTrackOption) -> serde_json::Value {
    serde_json::json!({
        "Type": "Subtitle",
        "Index": track.stream_index,
        "Codec": track.codec,
        "Language": track.language,
        "DisplayTitle": track.title.as_deref().unwrap_or_else(|| track.language.as_deref().unwrap_or("Subtitle")),
        "Title": track.title,
        "IsDefault": track.is_default,
        "IsForced": track.is_forced,
        "IsHearingImpaired": track.is_sdh,
        "IsExternal": matches!(
            track.delivery_kind,
            volt_model::library::SubtitleDeliveryKind::ExternalText
                | volt_model::library::SubtitleDeliveryKind::ExternalImage
        ),
        "DeliveryMethod": if track.requires_transcode { "Encode" } else { "External" },
        "DeliveryUrl": track.delivery_url,
    })
}

fn jellyfin_hls_url(
    item_id: &str,
    source_id: &str,
    play_session_id: &str,
    token: Option<&str>,
    options: &EffectivePlaybackInfo,
) -> String {
    let mut url = format!("/Videos/{item_id}/master.m3u8");
    let mut first = true;
    push_query_param(&mut url, &mut first, "MediaSourceId", source_id);
    push_query_param(&mut url, &mut first, "PlaySessionId", play_session_id);
    // Apps pass this address to a video player that sends no sign-in of its own.
    if let Some(token) = token {
        push_query_param(&mut url, &mut first, "api_key", token);
    }
    push_query_param(&mut url, &mut first, "EnableDirectPlay", "false");
    push_query_param(
        &mut url,
        &mut first,
        "EnableDirectStream",
        bool_query_value(options.enable_direct_stream),
    );
    push_query_param(
        &mut url,
        &mut first,
        "EnableTranscoding",
        bool_query_value(options.enable_transcoding),
    );
    push_query_param(
        &mut url,
        &mut first,
        "AllowVideoStreamCopy",
        bool_query_value(options.allow_video_stream_copy),
    );
    push_query_param(
        &mut url,
        &mut first,
        "AllowAudioStreamCopy",
        bool_query_value(options.allow_audio_stream_copy),
    );
    if let Some(max_streaming_bitrate) = options.max_streaming_bitrate {
        push_query_param(
            &mut url,
            &mut first,
            "MaxStreamingBitrate",
            &max_streaming_bitrate.to_string(),
        );
    }
    if let Some(audio_stream_index) = options.audio_stream_index {
        push_query_param(
            &mut url,
            &mut first,
            "AudioStreamIndex",
            &audio_stream_index.to_string(),
        );
    }
    if let Some(subtitle_stream_index) = options.subtitle_stream_index {
        push_query_param(
            &mut url,
            &mut first,
            "SubtitleStreamIndex",
            &subtitle_stream_index.to_string(),
        );
    }
    if let Some(max_audio_channels) = options.max_audio_channels {
        push_query_param(
            &mut url,
            &mut first,
            "MaxAudioChannels",
            &max_audio_channels.to_string(),
        );
    }
    if let Some(start_position_ms) = options.start_position_ms {
        push_query_param(
            &mut url,
            &mut first,
            "StartTimeTicks",
            &start_position_ms
                .saturating_mul(TICKS_PER_MILLISECOND_U64)
                .to_string(),
        );
    }
    url
}

fn push_query_param(url: &mut String, first: &mut bool, name: &str, value: &str) {
    if *first {
        url.push('?');
        *first = false;
    } else {
        url.push('&');
    }
    url.push_str(name);
    url.push('=');
    url.push_str(value);
}

fn bool_query_value(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn effective_playback_info(
    query: PlaybackInfoQuery,
    body: Option<PlaybackInfoBody>,
) -> std::result::Result<EffectivePlaybackInfo, Response> {
    let body = body.unwrap_or_default();
    Ok(EffectivePlaybackInfo {
        max_streaming_bitrate: optional_u64(
            query
                .max_streaming_bitrate
                .or(body.max_streaming_bitrate)
                .or_else(|| profile_bitrate(body.device_profile.as_ref())),
        )?,
        audio_stream_index: stream_index(query.audio_stream_index.or(body.audio_stream_index))?,
        subtitle_stream_index: stream_index(
            query.subtitle_stream_index.or(body.subtitle_stream_index),
        )?,
        device_profile: body.device_profile,
        media_source_id: query.media_source_id.or(body.media_source_id),
        enable_direct_play: query
            .enable_direct_play
            .or(body.enable_direct_play)
            .unwrap_or(true),
        enable_direct_stream: query
            .enable_direct_stream
            .or(body.enable_direct_stream)
            .unwrap_or(true),
        enable_transcoding: query
            .enable_transcoding
            .or(body.enable_transcoding)
            .unwrap_or(true),
        allow_video_stream_copy: query
            .allow_video_stream_copy
            .or(body.allow_video_stream_copy)
            .unwrap_or(true),
        allow_audio_stream_copy: query
            .allow_audio_stream_copy
            .or(body.allow_audio_stream_copy)
            .unwrap_or(true),
        max_audio_channels: optional_u32(query.max_audio_channels.or(body.max_audio_channels))?,
        start_position_ms: optional_ticks_to_ms(query.start_time_ticks.or(body.start_time_ticks))?,
    })
}

fn playback_profile(options: &EffectivePlaybackInfo) -> PlaybackProfile {
    let mut profile = PlaybackProfile {
        browser_family: volt_server_core::playback::service::JELLYFIN_FAMILY.to_string(),
        browser_version: None,
        supported_direct_play_containers: if options.enable_direct_play
            || options.enable_direct_stream
        {
            [
                "mp4", "mkv", "matroska", "mov", "webm", "mp3", "flac", "aac", "m4a",
            ]
            .into_iter()
            .map(str::to_string)
            .collect()
        } else {
            Vec::new()
        },
        supported_video_codecs: if options.allow_video_stream_copy {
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
        supported_audio_codecs: if options.allow_audio_stream_copy {
            ["aac", "mp3", "flac", "opus", "vorbis", "ac3", "eac3"]
                .into_iter()
                .map(|codec| PlaybackAudioCodecSupport {
                    codec: codec.to_string(),
                    max_channels: options.max_audio_channels,
                    max_bitrate_bps: None,
                    max_sample_rate_hz: None,
                    max_bit_depth: None,
                })
                .collect()
        } else {
            Vec::new()
        },
        supports_native_hls: Some(options.enable_direct_stream || options.enable_transcoding),
        supports_managed_hls: Some(options.enable_transcoding),
        supports_playback_rate: Some(true),
        supports_picture_in_picture: Some(false),
        supports_air_play: Some(false),
        supports_native_audio_tracks: Some(true),
        supports_text_subtitles: true,
        supports_image_subtitles: options.enable_transcoding,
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
        max_bitrate_bps: options.max_streaming_bitrate,
        bandwidth_hint_bps: options.max_streaming_bitrate,
        supports_hls_fmp4: options.enable_transcoding || options.enable_direct_stream,
    };
    if let Some(device_profile) = &options.device_profile {
        device_profile.apply(&mut profile);
    }
    profile
}

fn profile_bitrate(device_profile: Option<&ClientDeviceProfile>) -> Option<i64> {
    device_profile?
        .max_streaming_bitrate
        .filter(|bitrate| *bitrate > 0)
}

fn effective_live_stream_info(
    query: &OpenLiveStreamQuery,
    body: &OpenLiveStreamBody,
) -> std::result::Result<EffectivePlaybackInfo, Response> {
    Ok(EffectivePlaybackInfo {
        max_streaming_bitrate: optional_u64(
            query
                .max_streaming_bitrate
                .or(body.max_streaming_bitrate)
                .or_else(|| profile_bitrate(body.device_profile.as_ref())),
        )?,
        audio_stream_index: stream_index(query.audio_stream_index.or(body.audio_stream_index))?,
        subtitle_stream_index: stream_index(
            query.subtitle_stream_index.or(body.subtitle_stream_index),
        )?,
        device_profile: body.device_profile.clone(),
        media_source_id: query
            .media_source_id
            .clone()
            .or_else(|| body.media_source_id.clone()),
        enable_direct_play: true,
        enable_direct_stream: true,
        enable_transcoding: true,
        allow_video_stream_copy: true,
        allow_audio_stream_copy: true,
        max_audio_channels: optional_u32(query.max_audio_channels.or(body.max_audio_channels))?,
        start_position_ms: optional_ticks_to_ms(query.start_time_ticks.or(body.start_time_ticks))?,
    })
}

/// Apps send -1 for "no track", for example when subtitles are off.
fn stream_index(value: Option<i64>) -> std::result::Result<Option<u32>, Response> {
    optional_u32(value.filter(|index| *index != -1))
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

const MAX_CONCURRENT_BITRATE_TESTS: usize = 4;

fn random_bitrate_test_bytes(size: usize, salt: u64) -> Vec<u8> {
    let mut state = (u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default(),
    )
    .unwrap_or(0xa5a5_5a5a_d3c3_b4b4)
        ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        | 1;
    let mut bytes = Vec::with_capacity(size);
    while bytes.len() < size {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(size);
    bytes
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
