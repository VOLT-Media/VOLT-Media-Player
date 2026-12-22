use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{PlaybackSessionId, UserId};
use volt_model::playback::model::{
    EndPlaybackSessionInput, PingPlaybackSessionInput, PlaybackAudioCodecSupport,
    PlaybackDecisionInput, PlaybackMethod, PlaybackProfile, PlaybackProgressInput,
    PlaybackVideoCodecSupport, StartPlaybackInput,
};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

const TICKS_PER_MILLISECOND: i64 = 10_000;

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaybackPingQuery {
    play_session_id: String,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct PlaybackStartRequest {
    #[serde(default, alias = "ItemId", alias = "itemId")]
    item_id: Option<String>,
    #[serde(default, alias = "AudioStreamIndex", alias = "audioStreamIndex")]
    audio_stream_index: Option<i64>,
    #[serde(default, alias = "SubtitleStreamIndex", alias = "subtitleStreamIndex")]
    subtitle_stream_index: Option<i64>,
    #[serde(default, alias = "PlaySessionId", alias = "playSessionId")]
    play_session_id: Option<String>,
    #[serde(
        default,
        alias = "PositionTicks",
        alias = "positionTicks",
        alias = "StartTimeTicks",
        alias = "startTimeTicks"
    )]
    position_ticks: Option<i64>,
    #[serde(default, alias = "IsPaused", alias = "isPaused")]
    is_paused: Option<bool>,
    #[serde(default, alias = "IsMuted", alias = "isMuted")]
    is_muted: Option<bool>,
    #[serde(default, alias = "VolumeLevel", alias = "volumeLevel")]
    volume_level: Option<u32>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct PlaybackProgressRequest {
    #[serde(default, alias = "PlaySessionId", alias = "playSessionId")]
    play_session_id: Option<String>,
    #[serde(default, alias = "PositionTicks", alias = "positionTicks")]
    position_ticks: Option<i64>,
    #[serde(default, alias = "IsPaused", alias = "isPaused")]
    is_paused: Option<bool>,
    #[serde(default, alias = "IsMuted", alias = "isMuted")]
    is_muted: Option<bool>,
    #[serde(default, alias = "VolumeLevel", alias = "volumeLevel")]
    volume_level: Option<u32>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct PlaybackStoppedRequest {
    #[serde(default, alias = "PlaySessionId", alias = "playSessionId")]
    play_session_id: Option<String>,
    #[serde(default, alias = "PositionTicks", alias = "positionTicks")]
    position_ticks: Option<i64>,
}

pub(crate) async fn playback_start_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<PlaybackStartRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    playback_start_response(&state, &actor, request)
}

pub(crate) async fn legacy_playback_start_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(mut request): Query<PlaybackStartRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    request.item_id = Some(item_id);

    playback_start_response(&state, &actor, request)
}

pub(crate) async fn legacy_user_playback_start_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
    Query(mut request): Query<PlaybackStartRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Err(response) = ensure_requested_user_is_actor(&actor, user_id) {
        return response;
    }
    request.item_id = Some(item_id);

    playback_start_response(&state, &actor, request)
}

pub(crate) async fn playback_progress_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<PlaybackProgressRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let input = match progress_input(request) {
        Ok(input) => input,
        Err(response) => return response,
    };

    match state.app.report_playback_progress(&actor, &input) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to report jellyfin-compatible playback progress");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn legacy_playback_progress_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_item_id): AxumPath<String>,
    Query(request): Query<PlaybackProgressRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    playback_progress_response(&state, &actor, request)
}

pub(crate) async fn legacy_user_playback_progress_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _item_id)): AxumPath<(String, String)>,
    Query(request): Query<PlaybackProgressRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Err(response) = ensure_requested_user_is_actor(&actor, user_id) {
        return response;
    }

    playback_progress_response(&state, &actor, request)
}

pub(crate) async fn playback_ping_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<PlaybackPingQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let playback_session_id = match playback_session_id(&query.play_session_id) {
        Ok(playback_session_id) => playback_session_id,
        Err(response) => return response,
    };

    match state.app.ping_playback_session(
        &actor,
        &PingPlaybackSessionInput {
            playback_session_id,
        },
    ) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to ping jellyfin-compatible playback session");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn playback_stopped_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<PlaybackStoppedRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let input = match stopped_input(request) {
        Ok(input) => input,
        Err(response) => return response,
    };

    match state.app.end_playback_session(&actor, &input) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to stop jellyfin-compatible playback session");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn legacy_playback_stopped_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_item_id): AxumPath<String>,
    Query(request): Query<PlaybackStoppedRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    playback_stopped_response(&state, &actor, request)
}

pub(crate) async fn legacy_user_playback_stopped_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, _item_id)): AxumPath<(String, String)>,
    Query(request): Query<PlaybackStoppedRequest>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Err(response) = ensure_requested_user_is_actor(&actor, user_id) {
        return response;
    }

    playback_stopped_response(&state, &actor, request)
}

fn playback_start_response(
    state: &ApiState,
    actor: &ActorContext,
    request: PlaybackStartRequest,
) -> Response {
    if request
        .play_session_id
        .as_deref()
        .and_then(normalized_value)
        .is_some()
    {
        return playback_progress_response(state, actor, request.into());
    }

    let Some(item_id) = request.item_id.as_deref().and_then(normalized_value) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let audio_stream_index = match optional_u32(request.audio_stream_index) {
        Ok(index) => index,
        Err(response) => return response,
    };
    let subtitle_stream_index = match optional_u32(request.subtitle_stream_index) {
        Ok(index) => index,
        Err(response) => return response,
    };
    let start_position_ms = match ticks_to_ms(request.position_ticks.unwrap_or_default()) {
        Ok(position_ms) => Some(position_ms),
        Err(response) => return response,
    };
    let decision = match state.app.playback_decision(
        actor,
        &PlaybackDecisionInput {
            media_id: item_id.to_string(),
            media_source_id: None,
            playback_profile: jellyfin_playback_profile(),
            selected_audio_track_index: audio_stream_index,
            selected_subtitle_track_index: subtitle_stream_index,
        },
    ) {
        Ok(decision) => decision,
        Err(error) => {
            warn!(%error, item_id, "failed to resolve jellyfin-compatible playback start");
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    if decision.recommended_method == PlaybackMethod::Unsupported {
        return StatusCode::BAD_REQUEST.into_response();
    }

    match state.app.start_playback(
        actor,
        &StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms,
        },
    ) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, item_id, "failed to start jellyfin-compatible playback session");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn playback_progress_response(
    state: &ApiState,
    actor: &ActorContext,
    request: PlaybackProgressRequest,
) -> Response {
    let input = match progress_input(request) {
        Ok(input) => input,
        Err(response) => return response,
    };

    match state.app.report_playback_progress(actor, &input) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to report jellyfin-compatible playback progress");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn playback_stopped_response(
    state: &ApiState,
    actor: &ActorContext,
    request: PlaybackStoppedRequest,
) -> Response {
    let input = match stopped_input(request) {
        Ok(input) => input,
        Err(response) => return response,
    };

    match state.app.end_playback_session(actor, &input) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to stop jellyfin-compatible playback session");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn progress_input(
    request: PlaybackProgressRequest,
) -> std::result::Result<PlaybackProgressInput, Response> {
    let playback_session_id = required_play_session_id(request.play_session_id)?;
    let position_ms = ticks_to_ms(request.position_ticks.unwrap_or_default())?;
    if request
        .volume_level
        .is_some_and(|volume_level| volume_level > 100)
    {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    Ok(PlaybackProgressInput {
        playback_session_id,
        position_ms,
        is_paused: request.is_paused,
        is_muted: request.is_muted,
        volume_level: request.volume_level,
    })
}

impl From<PlaybackStartRequest> for PlaybackProgressRequest {
    fn from(request: PlaybackStartRequest) -> Self {
        Self {
            play_session_id: request.play_session_id,
            position_ticks: request.position_ticks,
            is_paused: request.is_paused,
            is_muted: request.is_muted,
            volume_level: request.volume_level,
        }
    }
}

fn stopped_input(
    request: PlaybackStoppedRequest,
) -> std::result::Result<EndPlaybackSessionInput, Response> {
    Ok(EndPlaybackSessionInput {
        playback_session_id: required_play_session_id(request.play_session_id)?,
        position_ms: ticks_to_ms(request.position_ticks.unwrap_or_default())?,
    })
}

fn required_play_session_id(
    play_session_id: Option<String>,
) -> std::result::Result<PlaybackSessionId, Response> {
    let Some(play_session_id) = play_session_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    playback_session_id(&play_session_id)
}

fn playback_session_id(value: &str) -> std::result::Result<PlaybackSessionId, Response> {
    value
        .parse()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn ticks_to_ms(position_ticks: i64) -> std::result::Result<u64, Response> {
    if position_ticks < 0 {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    Ok(u64::try_from(position_ticks / TICKS_PER_MILLISECOND).unwrap_or_default())
}

fn optional_u32(value: Option<i64>) -> std::result::Result<Option<u32>, Response> {
    value
        .map(u32::try_from)
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn normalized_value(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn ensure_requested_user_is_actor(
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<(), Response> {
    if actor.is_system || actor.user.as_ref().is_some_and(|user| user.id == user_id) {
        return Ok(());
    }
    Err(StatusCode::FORBIDDEN.into_response())
}

fn jellyfin_playback_profile() -> PlaybackProfile {
    PlaybackProfile {
        browser_family: volt_server_core::playback::service::JELLYFIN_FAMILY.to_string(),
        browser_version: None,
        supported_direct_play_containers: [
            "mp4", "mkv", "matroska", "mov", "webm", "mp3", "flac", "aac", "m4a",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        supported_video_codecs: ["h264", "hevc", "av1", "vp9", "mpeg4"]
            .into_iter()
            .map(|codec| PlaybackVideoCodecSupport {
                codec: codec.to_string(),
                profiles: Vec::new(),
                max_level: None,
            })
            .collect(),
        supported_audio_codecs: ["aac", "mp3", "flac", "opus", "vorbis", "ac3", "eac3"]
            .into_iter()
            .map(|codec| PlaybackAudioCodecSupport {
                codec: codec.to_string(),
                max_channels: None,
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            })
            .collect(),
        supports_native_hls: Some(true),
        supports_managed_hls: Some(true),
        supports_playback_rate: Some(true),
        supports_picture_in_picture: Some(false),
        supports_air_play: Some(false),
        supports_native_audio_tracks: Some(true),
        supports_text_subtitles: true,
        supports_image_subtitles: true,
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
        max_bitrate_bps: None,
        bandwidth_hint_bps: None,
        supports_hls_fmp4: true,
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
