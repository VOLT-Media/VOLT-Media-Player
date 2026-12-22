use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::header::{AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use volt_model::identity::ids::MediaSourceId;
use volt_server_core::app::UploadSubtitleInput;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, is_remote_request};

const DEFAULT_SUBTITLE_SEGMENT_LENGTH_SECS: u64 = 30;
const TICKS_PER_SECOND: u64 = 10_000_000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubtitleQuery {
    #[serde(alias = "ApiKey")]
    api_key: Option<String>,
    #[serde(alias = "StartPositionTicks")]
    start_position_ticks: Option<u64>,
    #[serde(alias = "EndPositionTicks")]
    end_position_ticks: Option<u64>,
    #[serde(alias = "CopyTimestamps")]
    copy_timestamps: Option<bool>,
    #[serde(alias = "AddVttTimeMap")]
    add_vtt_time_map: Option<bool>,
    #[serde(alias = "SegmentLength")]
    segment_length: Option<u64>,
}

struct SubtitleAuth {
    actor: ActorContext,
    access_token: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct FallbackFontResponse {
    name: String,
    size: u64,
    date_created: String,
    date_modified: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSubtitleSearchQuery {
    #[serde(alias = "ApiKey")]
    api_key: Option<String>,
    #[serde(alias = "IsPerfectMatch")]
    is_perfect_match: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSubtitleDownloadQuery {
    #[serde(alias = "ApiKey")]
    api_key: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct RemoteSubtitleInfoResponse {
    three_letter_iso_language_name: String,
    id: String,
    provider_name: &'static str,
    name: String,
    format: String,
    author: Option<String>,
    comment: Option<String>,
    date_created: Option<String>,
    community_rating: Option<f32>,
    frame_rate: Option<f32>,
    download_count: Option<u64>,
    is_hash_match: bool,
    ai_translated: bool,
    machine_translated: bool,
    forced: bool,
    hearing_impaired: bool,
}

impl From<volt_server_core::remote_subtitles::RemoteSubtitle> for RemoteSubtitleInfoResponse {
    fn from(value: volt_server_core::remote_subtitles::RemoteSubtitle) -> Self {
        Self {
            three_letter_iso_language_name: value.language_iso3,
            id: value.id,
            provider_name: volt_server_core::remote_subtitles::PROVIDER_NAME,
            name: value.name,
            format: value.format,
            author: value.author,
            comment: value.comment,
            date_created: value.date_created,
            community_rating: value.community_rating,
            frame_rate: value.frame_rate,
            download_count: value.download_count,
            is_hash_match: value.is_hash_match,
            ai_translated: value.ai_translated,
            machine_translated: value.machine_translated,
            forced: value.forced,
            hearing_impaired: value.hearing_impaired,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UploadSubtitleRequest {
    #[serde(alias = "Language")]
    language: String,
    #[serde(alias = "Format")]
    format: String,
    #[serde(alias = "IsForced")]
    is_forced: bool,
    #[serde(alias = "IsHearingImpaired")]
    is_hearing_impaired: bool,
    #[serde(alias = "Data")]
    data: String,
}

impl UploadSubtitleRequest {
    fn into_input(self) -> UploadSubtitleInput {
        UploadSubtitleInput {
            language: self.language,
            format: self.format,
            is_forced: self.is_forced,
            is_hearing_impaired: self.is_hearing_impaired,
            data: self.data,
        }
    }
}

pub(crate) async fn fallback_fonts_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if let Err(response) =
        authenticated_actor(&state, &headers, peer_addr, &SubtitleQuery::default())
    {
        return response;
    }

    (StatusCode::OK, Json(Vec::<FallbackFontResponse>::new())).into_response()
}

pub(crate) async fn fallback_font_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_name): AxumPath<String>,
) -> Response {
    if let Err(response) =
        authenticated_actor(&state, &headers, peer_addr, &SubtitleQuery::default())
    {
        return response;
    }

    StatusCode::OK.into_response()
}

pub(crate) async fn remote_subtitle_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, language)): AxumPath<(String, String)>,
    Query(query): Query<RemoteSubtitleSearchQuery>,
) -> Response {
    let auth_query = SubtitleQuery {
        api_key: query.api_key,
        ..SubtitleQuery::default()
    };
    let perfect_only = query.is_perfect_match.unwrap_or(false);
    let auth = match authenticated_actor(&state, &headers, peer_addr, &auth_query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    if let Err(response) = ensure_subtitle_item_visible(&state, &auth.actor, item_id.as_str()) {
        return response;
    }
    let action_context = state.app.http_action_context(is_remote_request(peer_addr));
    let app = state.app.clone();
    let actor = auth.actor;
    // The provider client is blocking HTTP.
    let result = tokio::task::spawn_blocking(move || {
        app.search_remote_subtitles(&action_context, &actor, item_id.as_str(), language.as_str())
    })
    .await;
    match result {
        Ok(Ok(Some(results))) => {
            let results = results
                .into_iter()
                .filter(|result| !perfect_only || result.is_hash_match)
                .map(RemoteSubtitleInfoResponse::from)
                .collect::<Vec<_>>();
            (StatusCode::OK, Json(results)).into_response()
        }
        Ok(Ok(None)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => remote_subtitle_error(error),
        Err(error) => {
            tracing::warn!(%error, "remote subtitle search task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn remote_subtitle_download_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, subtitle_id)): AxumPath<(String, String)>,
    Query(query): Query<RemoteSubtitleDownloadQuery>,
) -> Response {
    let auth_query = SubtitleQuery {
        api_key: query.api_key,
        ..SubtitleQuery::default()
    };
    let auth = match authenticated_actor(&state, &headers, peer_addr, &auth_query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    if let Err(response) = ensure_subtitle_item_visible(&state, &auth.actor, item_id.as_str()) {
        return response;
    }
    let action_context = state.app.http_action_context(is_remote_request(peer_addr));
    let app = state.app.clone();
    let actor = auth.actor;
    let result = tokio::task::spawn_blocking(move || {
        app.download_remote_subtitle(&action_context, &actor, item_id.as_str(), subtitle_id.as_str())
    })
    .await;
    match result {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => remote_subtitle_error(error),
        Err(error) => {
            tracing::warn!(%error, "remote subtitle download task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn remote_subtitle_error(error: anyhow::Error) -> Response {
    let message = error.to_string();
    // Authorization failures arrive as AuthorizationError messages.
    if matches!(message.as_str(), "forbidden" | "authentication required")
        || message.ends_with("is not allowed")
    {
        return forbidden_response(message);
    }
    if message.contains("not configured") {
        return (StatusCode::SERVICE_UNAVAILABLE, message).into_response();
    }
    if message.contains("unknown remote subtitle id") || message.contains("unsupported subtitle language") {
        return (StatusCode::BAD_REQUEST, message).into_response();
    }
    tracing::warn!(%message, "remote subtitle provider request failed");
    (StatusCode::BAD_GATEWAY, message).into_response()
}

pub(crate) async fn upload_subtitle_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<SubtitleQuery>,
    body: Bytes,
) -> Response {
    let auth = match authenticated_actor(&state, &headers, peer_addr, &query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };

    let payload: UploadSubtitleRequest = match required_json_body(&body, "subtitle upload") {
        Ok(payload) => payload,
        Err(response) => return response,
    };

    let action_context = state.app.http_action_context(is_remote_request(peer_addr));

    match state.app.upload_subtitle_with_action(
        &action_context,
        &auth.actor,
        item_id.as_str(),
        payload.into_input(),
    ) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

pub(crate) async fn delete_subtitle_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, stream_index)): AxumPath<(String, u32)>,
    Query(query): Query<SubtitleQuery>,
) -> Response {
    let auth = match authenticated_actor(&state, &headers, peer_addr, &query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };

    let action_context = state.app.http_action_context(is_remote_request(peer_addr));

    match state.app.delete_subtitle_artifact_with_action(
        &action_context,
        &auth.actor,
        item_id.as_str(),
        stream_index,
    ) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

pub(crate) async fn remote_subtitle_content_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_subtitle_id): AxumPath<String>,
    Query(query): Query<RemoteSubtitleDownloadQuery>,
) -> Response {
    let auth_query = SubtitleQuery {
        api_key: query.api_key,
        ..SubtitleQuery::default()
    };
    if let Err(response) = authenticated_actor(&state, &headers, peer_addr, &auth_query) {
        return response;
    }

    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn subtitle_stream_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, media_source_id, stream_index, stream_name)): AxumPath<(
        String,
        String,
        u32,
        String,
    )>,
    Query(query): Query<SubtitleQuery>,
) -> Response {
    subtitle_stream_response(
        &state,
        &headers,
        peer_addr,
        &item_id,
        &media_source_id,
        stream_index,
        &stream_name,
        None,
        &query,
    )
}

pub(crate) async fn subtitle_stream_with_ticks_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, media_source_id, stream_index, route_start_position_ticks, stream_name)): AxumPath<(
        String,
        String,
        u32,
        u64,
        String,
    )>,
    Query(query): Query<SubtitleQuery>,
) -> Response {
    subtitle_stream_response(
        &state,
        &headers,
        peer_addr,
        &item_id,
        &media_source_id,
        stream_index,
        &stream_name,
        Some(route_start_position_ticks),
        &query,
    )
}

pub(crate) async fn subtitle_manifest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((_item_id, media_source_id, stream_index)): AxumPath<(String, String, u32)>,
    Query(query): Query<SubtitleQuery>,
) -> Response {
    let media_source_id = match media_source_id.parse::<MediaSourceId>() {
        Ok(media_source_id) => media_source_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let auth = match authenticated_actor(&state, &headers, peer_addr, &query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    match state
        .app
        .subtitle_artifact_vtt(&auth.actor, media_source_id, stream_index)
    {
        Ok(Some(_)) => {
            let segment_length_secs = query
                .segment_length
                .unwrap_or(DEFAULT_SUBTITLE_SEGMENT_LENGTH_SECS);
            if segment_length_secs == 0 {
                return StatusCode::BAD_REQUEST.into_response();
            }
            (
                StatusCode::OK,
                [(CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                subtitle_manifest(segment_length_secs, &auth.access_token),
            )
                .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

fn subtitle_stream_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    _item_id: &str,
    media_source_id: &str,
    stream_index: u32,
    stream_name: &str,
    route_start_position_ticks: Option<u64>,
    query: &SubtitleQuery,
) -> Response {
    if !stream_name_is_webvtt(stream_name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let media_source_id = match media_source_id.parse::<MediaSourceId>() {
        Ok(media_source_id) => media_source_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let auth = match authenticated_actor(state, headers, peer_addr, query) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let start_position_ticks = query.start_position_ticks.or(route_start_position_ticks);
    if let (Some(start), Some(end)) = (start_position_ticks, query.end_position_ticks)
        && end <= start
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let _copy_timestamps = query.copy_timestamps.unwrap_or(false);

    match state
        .app
        .subtitle_artifact_vtt(&auth.actor, media_source_id, stream_index)
    {
        Ok(Some(mut contents)) => {
            if query.add_vtt_time_map.unwrap_or(false) {
                contents = add_vtt_time_map(contents);
            }
            (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, "text/vtt; charset=utf-8"),
                    (CONTENT_DISPOSITION, "inline"),
                ],
                contents,
            )
                .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

fn subtitle_manifest(segment_length_secs: u64, access_token: &str) -> String {
    let end_ticks = segment_length_secs.saturating_mul(TICKS_PER_SECOND);
    [
        "#EXTM3U".to_string(),
        format!("#EXT-X-TARGETDURATION:{segment_length_secs}"),
        "#EXT-X-VERSION:3".to_string(),
        "#EXT-X-MEDIA-SEQUENCE:0".to_string(),
        "#EXT-X-PLAYLIST-TYPE:VOD".to_string(),
        format!("#EXTINF:{segment_length_secs}.000,"),
        format!(
            "stream.vtt?CopyTimestamps=true&AddVttTimeMap=true&StartPositionTicks=0&EndPositionTicks={end_ticks}&ApiKey={access_token}"
        ),
        "#EXT-X-ENDLIST".to_string(),
    ]
    .join("\n")
        + "\n"
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    query: &SubtitleQuery,
) -> std::result::Result<SubtitleAuth, Response> {
    let Some(access_token) = bearer_token(headers)
        .map(ToString::to_string)
        .or_else(|| query.api_key.clone())
    else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = state
        .app
        .authenticate_access_token(&access_token, request_is_remote)
        .map_err(|error| forbidden_response(error.to_string()))?;
    Ok(SubtitleAuth {
        actor,
        access_token,
    })
}

fn required_json_body<T>(body: &[u8], label: &'static str) -> std::result::Result<T, Response>
where
    T: DeserializeOwned,
{
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        tracing::warn!(%error, label, "failed to parse jellyfin-compatible subtitle body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn ensure_subtitle_item_visible(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<(), Response> {
    let Some(user_id) = actor.user_id() else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    crate::items_compat::ensure_item_visible(state, actor, user_id, item_id)
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn stream_name_is_webvtt(stream_name: &str) -> bool {
    let Some((prefix, format)) = stream_name.split_once('.') else {
        return false;
    };
    prefix.eq_ignore_ascii_case("Stream")
        && (format.eq_ignore_ascii_case("vtt") || format.eq_ignore_ascii_case("webvtt"))
}

fn add_vtt_time_map(contents: String) -> String {
    if contents.contains("X-TIMESTAMP-MAP") {
        return contents;
    }
    contents.replacen(
        "WEBVTT",
        "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000",
        1,
    )
}

fn forbidden_response(message: String) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": message })),
    )
        .into_response()
}
