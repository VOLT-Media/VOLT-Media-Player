use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use tracing::warn;
use volt_model::common::time::TimestampMs;
use volt_model::devices::capability::{DeviceCapability, DeviceClientCapabilities};
use volt_model::devices::device::DeviceProfile;
use volt_model::identity::ids::{SessionId, UserId};
use volt_model::identity::session::SessionSummary;
use volt_server_core::authz::model::ActorContext;

use crate::remote::{
    Target, general_command, play_message, playstate_from_name, playstate_message,
};
use crate::schema::{ApiState, is_away_from_home, request_actor};

const TICKS_PER_MS: u64 = 10_000;

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionsQuery {
    controllable_by_user_id: Option<String>,
    device_id: Option<String>,
    active_within_seconds: Option<u64>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CapabilitiesQuery {
    id: Option<String>,
    supports_media_control: Option<bool>,
    supports_persistent_identifier: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewingQuery {
    session_id: Option<String>,
    item_id: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SessionInfoResponse {
    play_state: Option<serde_json::Value>,
    additional_users: Option<Vec<serde_json::Value>>,
    capabilities: ClientCapabilitiesResponse,
    remote_end_point: String,
    playable_media_types: Vec<String>,
    id: String,
    user_id: String,
    user_name: String,
    client: String,
    last_activity_date: String,
    last_playback_check_in: String,
    last_paused_date: Option<&'static str>,
    device_name: String,
    device_type: Option<&'static str>,
    now_playing_item: Option<serde_json::Value>,
    now_viewing_item: Option<serde_json::Value>,
    device_id: String,
    application_version: &'static str,
    transcoding_info: Option<serde_json::Value>,
    is_active: bool,
    supports_media_control: bool,
    supports_remote_control: bool,
    now_playing_queue: Option<Vec<serde_json::Value>>,
    has_custom_device_name: bool,
    playlist_item_id: Option<&'static str>,
    server_id: String,
    user_primary_image_tag: Option<&'static str>,
    supported_commands: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ClientCapabilitiesResponse {
    playable_media_types: Vec<String>,
    supported_commands: Vec<String>,
    supports_media_control: bool,
    supports_persistent_identifier: bool,
    device_profile: Option<serde_json::Value>,
    app_store_url: Option<String>,
    icon_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FullCapabilitiesRequest {
    #[serde(default, alias = "PlayableMediaTypes")]
    playable_media_types: Option<StringList>,
    #[serde(default, alias = "SupportedCommands")]
    supported_commands: Option<StringList>,
    #[serde(default, alias = "SupportsMediaControl")]
    supports_media_control: Option<bool>,
    #[serde(default, alias = "SupportsPersistentIdentifier")]
    supports_persistent_identifier: Option<bool>,
    #[serde(default, alias = "DeviceProfile")]
    device_profile: Option<serde_json::Value>,
    #[serde(default, alias = "AppStoreUrl")]
    app_store_url: Option<String>,
    #[serde(default, alias = "IconUrl")]
    icon_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StringList {
    Values(Vec<String>),
    CommaDelimited(String),
}

pub(crate) async fn sessions_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<SessionsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let own_session = state.app.session(&actor).map(|session| session.id);
    let visible = match state.app.sessions(&actor) {
        Ok(sessions) => sessions,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible sessions");
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    // Besides the caller itself, only apps that are open right now: those are the
    // ones a remote control can reach.
    let sessions = visible
        .into_iter()
        .map(|session| {
            let player = state.remote.player(session.id);
            (session, player)
        })
        .filter(|(session, player)| {
            !session.revoked
                && (player.is_some() || Some(session.id) == own_session)
                && matches_session_query(session, player.is_some(), &query)
                && (query.controllable_by_user_id.is_none()
                    || state.app.can_control_session(&actor, session))
        })
        .collect::<Vec<_>>();
    if sessions.is_empty() {
        return (StatusCode::OK, Json(Vec::<SessionInfoResponse>::new())).into_response();
    }

    let server_id = match server_id(&state, "jellyfin-compatible sessions") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let devices = state.app.devices(&actor).unwrap_or_default();
    let response = sessions
        .iter()
        .map(|(session, player)| {
            let device = devices.iter().find(|device| device.id == session.device_id);
            let own = Some(session.id) == own_session;
            let user_name = match actor.user.as_ref() {
                Some(user) if user.id == session.user_id => user.username.clone(),
                _ => state
                    .app
                    .user(&actor, session.user_id)
                    .ok()
                    .flatten()
                    .map(|account| account.profile.username)
                    .unwrap_or_default(),
            };
            let end_point = own.then(|| peer_addr.ip().to_string()).unwrap_or_default();
            let mut info = session_info(session, user_name, device, &server_id, end_point);
            if let Some(player) = player {
                info.show_player(player, &server_id);
            }
            info
        })
        .collect::<Vec<_>>();

    (StatusCode::OK, Json(response)).into_response()
}

impl SessionInfoResponse {
    fn show_player(&mut self, player: &Target, server_id: &str) {
        self.supports_media_control = true;
        self.supports_remote_control = true;
        let Some(playing) = &player.playing else {
            return;
        };
        let ticks = |ms: u64| ms.saturating_mul(TICKS_PER_MS);
        let position = if playing.paused || playing.buffering {
            playing.position_ms
        } else {
            playing.position_ms + player.age_ms
        };
        self.play_state = Some(json!({
            "PositionTicks": ticks(playing.duration_ms.map_or(position, |end| position.min(end))),
            "CanSeek": true,
            "IsPaused": playing.paused,
            "IsMuted": player.muted,
            "VolumeLevel": player.volume.map(|level| (level * 100.0).round() as u64),
            "AudioStreamIndex": playing.audio_track,
            "SubtitleStreamIndex": playing.subtitle_track,
            "RepeatMode": "RepeatNone",
        }));
        self.now_playing_item = Some(json!({
            "Id": playing.item_id,
            "ServerId": server_id,
            "Name": playing.title,
            "Type": match playing.playable_ref.split(':').next() {
                Some("movie") => "Movie",
                Some("episode") => "Episode",
                _ => "Video",
            },
            "MediaType": "Video",
            "RunTimeTicks": playing.duration_ms.map(ticks),
        }));
    }
}

pub(crate) async fn capabilities_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<CapabilitiesQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let session = match target_session_for_capabilities(&state, &actor, query.id.as_deref()) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let capabilities = client_capabilities_from_query(&query, raw_query.as_deref());
    match state
        .app
        .update_device_capabilities(&actor, session.device_id, &capabilities)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible session capabilities");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn full_capabilities_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<CapabilitiesQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let capabilities = match full_capabilities_request_body(&body) {
        Ok(capabilities) => capabilities,
        Err(response) => return response,
    };
    let session = match target_session_for_capabilities(&state, &actor, query.id.as_deref()) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let capabilities = client_capabilities_from_full_request(capabilities);
    match state
        .app
        .update_device_capabilities(&actor, session.device_id, &capabilities)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible full session capabilities");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn viewing_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ViewingQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if query
        .item_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(session_id) = query.session_id.as_deref().map(str::trim)
        && !session_id.is_empty()
        && let Err(response) = ensure_visible_session(&state, &actor, session_id)
    {
        return response;
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn logout_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state.app.sign_out(&actor, None) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to log out jellyfin-compatible session");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn remote_viewing_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(session_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    if let Err(response) = validate_remote_viewing_query(raw_query.as_deref()) {
        return response;
    }

    let argument = |key: &str| query_values(raw_query.as_deref(), key).into_iter().next();
    let message = general_command(
        "DisplayContent",
        json!({
            "ItemType": argument("itemType"),
            "ItemId": argument("itemId"),
            "ItemName": argument("itemName"),
        }),
    );
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| Some(message))
}

pub(crate) async fn remote_playing_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(session_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let raw_query = raw_query.as_deref();
    if let Err(response) = validate_remote_play_query(raw_query) {
        return response;
    }
    let number = |key: &str| {
        query_values(raw_query, key)
            .first()
            .and_then(|value| value.parse::<i64>().ok())
    };
    let items = query_values(raw_query, "itemIds");
    let first = number("startIndex")
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| items.get(index))
        .unwrap_or(&items[0]);
    let app = state.app.clone();
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| {
        Some(play_message(
            &query_values(raw_query, "playCommand")[0],
            &items,
            number("startPositionTicks")
                .and_then(|ticks| u64::try_from(ticks).ok())
                .map(|ticks| ticks / TICKS_PER_MS),
            app.playable_ref_for_item_id(first).as_deref(),
            number("audioStreamIndex"),
            number("subtitleStreamIndex"),
        ))
    })
}

pub(crate) async fn remote_playstate_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((session_id, command)): AxumPath<(String, String)>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    if command.trim().is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let seek_ticks = query_values(raw_query.as_deref(), "seekPositionTicks")
        .first()
        .and_then(|value| value.parse::<u64>().ok());
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| {
        playstate_from_name(&command).map(|name| playstate_message(name, seek_ticks))
    })
}

pub(crate) async fn remote_system_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((session_id, command)): AxumPath<(String, String)>,
) -> Response {
    if command.trim().is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| {
        Some(general_command(command.trim(), json!({})))
    })
}

pub(crate) async fn remote_general_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((session_id, command)): AxumPath<(String, String)>,
) -> Response {
    if command.trim().is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| {
        Some(general_command(command.trim(), json!({})))
    })
}

pub(crate) async fn remote_full_general_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(session_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |_| {
        let body = serde_json::from_slice::<Value>(&body).ok()?;
        let name = body_field(&body, "Name")?.as_str()?;
        let arguments = body_field(&body, "Arguments").cloned();
        Some(general_command(name, arguments.unwrap_or_default()))
    })
}

pub(crate) async fn remote_message_command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(session_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    send_remote_session_command(&state, &headers, peer_addr, &session_id, |actor| {
        let body = serde_json::from_slice::<Value>(&body).ok()?;
        let text = body_field(&body, "Text")?.as_str()?.trim();
        let sender = actor.user.as_ref().map(|user| user.display_name.as_str());
        let header = body_field(&body, "Header")
            .and_then(Value::as_str)
            .filter(|header| !header.trim().is_empty())
            .or(sender);
        (!text.is_empty()).then(|| {
            general_command(
                "DisplayMessage",
                json!({
                    "Header": header,
                    "Text": text,
                    "TimeoutMs": body_field(&body, "TimeoutMs"),
                }),
            )
        })
    })
}

/// Jellyfin clients send either `Name` or `name`.
fn body_field<'a>(body: &'a Value, name: &str) -> Option<&'a Value> {
    body.as_object()?
        .iter()
        .find(|(key, value)| key.eq_ignore_ascii_case(name) && !value.is_null())
        .map(|(_, value)| value)
}

pub(crate) async fn add_session_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((session_id, user_id)): AxumPath<(String, String)>,
) -> Response {
    accept_session_user_membership_command(state, headers, peer_addr, &session_id, &user_id)
}

pub(crate) async fn remove_session_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((session_id, user_id)): AxumPath<(String, String)>,
) -> Response {
    accept_session_user_membership_command(state, headers, peer_addr, &session_id, &user_id)
}

fn session_info(
    session: &SessionSummary,
    user_name: String,
    device: Option<&DeviceProfile>,
    server_id: &str,
    remote_end_point: String,
) -> SessionInfoResponse {
    let last_seen_at = timestamp_to_rfc3339(session.last_seen_at.0);
    let device_name = device
        .map(|device| device.name.as_str())
        .unwrap_or("Volt Client")
        .to_string();
    let client = device
        .map(|device| device.platform.as_str())
        .unwrap_or("Volt")
        .to_string();
    let capabilities = device
        .map(client_capabilities_response)
        .unwrap_or_else(default_capabilities);
    let playable_media_types = capabilities.playable_media_types.clone();
    let supported_commands = capabilities.supported_commands.clone();
    let supports_media_control = capabilities.supports_media_control;

    SessionInfoResponse {
        play_state: None,
        additional_users: None,
        capabilities,
        remote_end_point,
        playable_media_types,
        id: session.id.to_string(),
        user_id: session.user_id.to_string(),
        user_name,
        client,
        last_activity_date: last_seen_at.clone(),
        last_playback_check_in: last_seen_at,
        last_paused_date: None,
        device_name,
        device_type: None,
        now_playing_item: None,
        now_viewing_item: None,
        device_id: session.device_id.to_string(),
        application_version: env!("CARGO_PKG_VERSION"),
        transcoding_info: None,
        is_active: !session.revoked,
        supports_media_control,
        supports_remote_control: supports_media_control,
        now_playing_queue: None,
        has_custom_device_name: false,
        playlist_item_id: None,
        server_id: server_id.to_string(),
        user_primary_image_tag: None,
        supported_commands,
    }
}

fn default_capabilities() -> ClientCapabilitiesResponse {
    ClientCapabilitiesResponse {
        playable_media_types: playable_media_types(),
        supported_commands: Vec::new(),
        supports_media_control: false,
        supports_persistent_identifier: true,
        device_profile: None,
        app_store_url: None,
        icon_url: None,
    }
}

fn client_capabilities_response(device: &DeviceProfile) -> ClientCapabilitiesResponse {
    if let Some(capabilities) = device.client_capabilities.as_ref() {
        return reported_client_capabilities_response(capabilities);
    }

    device_capabilities_response(&device.capabilities)
}

fn reported_client_capabilities_response(
    capabilities: &DeviceClientCapabilities,
) -> ClientCapabilitiesResponse {
    ClientCapabilitiesResponse {
        playable_media_types: capabilities.playable_media_types.clone(),
        supported_commands: capabilities.supported_commands.clone(),
        supports_media_control: capabilities.supports_media_control,
        supports_persistent_identifier: capabilities.supports_persistent_identifier,
        device_profile: capabilities.device_profile.clone(),
        app_store_url: capabilities.app_store_url.clone(),
        icon_url: capabilities.icon_url.clone(),
    }
}

fn device_capabilities_response(capabilities: &[DeviceCapability]) -> ClientCapabilitiesResponse {
    let supports_media_control = capabilities.iter().any(|capability| {
        matches!(
            capability,
            DeviceCapability::BrowserPlayback | DeviceCapability::NativePlayback
        )
    });
    ClientCapabilitiesResponse {
        playable_media_types: if supports_media_control {
            vec!["Video".to_string(), "Audio".to_string()]
        } else {
            Vec::new()
        },
        supported_commands: Vec::new(),
        supports_media_control,
        supports_persistent_identifier: true,
        device_profile: None,
        app_store_url: None,
        icon_url: None,
    }
}

fn playable_media_types() -> Vec<String> {
    vec![
        "Video".to_string(),
        "Audio".to_string(),
        "Photo".to_string(),
    ]
}

fn target_session_for_capabilities(
    state: &ApiState,
    actor: &ActorContext,
    session_id: Option<&str>,
) -> std::result::Result<SessionSummary, Response> {
    let Some(session_id) = normalized_query_value(session_id) else {
        return state
            .app
            .session(actor)
            .ok_or_else(|| StatusCode::NOT_FOUND.into_response());
    };
    let session_id = parse_session_id(session_id)?;
    let sessions = state.app.sessions(actor).map_err(|error| {
        warn!(%error, "failed to resolve jellyfin-compatible capabilities session");
        StatusCode::BAD_REQUEST.into_response()
    })?;
    sessions
        .into_iter()
        .find(|session| session.id == session_id)
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())
}

fn client_capabilities_from_query(
    query: &CapabilitiesQuery,
    raw_query: Option<&str>,
) -> DeviceClientCapabilities {
    DeviceClientCapabilities {
        playable_media_types: query_values(raw_query, "playableMediaTypes"),
        supported_commands: query_values(raw_query, "supportedCommands"),
        supports_media_control: query.supports_media_control.unwrap_or(false),
        supports_persistent_identifier: query.supports_persistent_identifier.unwrap_or(true),
        device_profile: None,
        app_store_url: None,
        icon_url: None,
    }
}

fn full_capabilities_request_body(
    body: &[u8],
) -> std::result::Result<FullCapabilitiesRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible full session capabilities body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn client_capabilities_from_full_request(
    request: FullCapabilitiesRequest,
) -> DeviceClientCapabilities {
    DeviceClientCapabilities {
        playable_media_types: request
            .playable_media_types
            .map(StringList::into_values)
            .unwrap_or_default(),
        supported_commands: request
            .supported_commands
            .map(StringList::into_values)
            .unwrap_or_default(),
        supports_media_control: request.supports_media_control.unwrap_or(false),
        supports_persistent_identifier: request.supports_persistent_identifier.unwrap_or(false),
        device_profile: request.device_profile,
        app_store_url: request.app_store_url,
        icon_url: request.icon_url,
    }
}

impl StringList {
    fn into_values(self) -> Vec<String> {
        match self {
            Self::Values(values) => values
                .into_iter()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect(),
            Self::CommaDelimited(value) => comma_delimited_strings(&value),
        }
    }
}

fn comma_delimited_strings(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn matches_session_query(
    session: &SessionSummary,
    connected: bool,
    query: &SessionsQuery,
) -> bool {
    if query
        .device_id
        .as_deref()
        .is_some_and(|device_id| device_id != session.device_id.to_string())
    {
        return false;
    }
    if let Some(active_within_seconds) = query.active_within_seconds.filter(|_| !connected) {
        let active_within_ms = active_within_seconds.saturating_mul(1000);
        let now_ms = TimestampMs::now().0;
        if now_ms.saturating_sub(session.last_seen_at.0) > active_within_ms {
            return false;
        }
    }
    true
}

fn validate_remote_play_query(raw_query: Option<&str>) -> std::result::Result<(), Response> {
    let play_commands = query_values(raw_query, "playCommand");
    let Some(play_command) = play_commands.first() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    if !is_supported_play_command(play_command) {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    if query_values(raw_query, "itemIds").is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    Ok(())
}

fn validate_remote_viewing_query(raw_query: Option<&str>) -> std::result::Result<(), Response> {
    for key in ["itemType", "itemId", "itemName"] {
        if query_values(raw_query, key).is_empty() {
            return Err(StatusCode::BAD_REQUEST.into_response());
        }
    }
    Ok(())
}

fn is_supported_play_command(value: &str) -> bool {
    ["PlayNow", "PlayNext", "PlayLast"]
        .iter()
        .any(|command| command.eq_ignore_ascii_case(value))
}

fn query_values(raw_query: Option<&str>, expected_key: &str) -> Vec<String> {
    let Some(raw_query) = raw_query else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case(expected_key) {
            continue;
        }
        values.extend(comma_delimited_strings(&value));
    }
    values
}

/// Delivers a remote-control message to the app behind `session_id`. Like Jellyfin,
/// answers 204 also when that app isn't open or `message` is empty.
fn send_remote_session_command(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    session_id: &str,
    message: impl FnOnce(&ActorContext) -> Option<Value>,
) -> Response {
    let actor = match authenticated_actor(state, headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let session = match visible_session(state, &actor, session_id) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !state.app.can_control_session(&actor, &session) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(message) = message(&actor)
        && !state.remote.send_to_player(session.id, &message)
    {
        state.sync_play.send_to_session(session.id, &message);
    }
    StatusCode::NO_CONTENT.into_response()
}

fn accept_session_user_membership_command(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    session_id: &str,
    user_id: &str,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_visible_session(&state, &actor, session_id) {
        return response;
    }
    let user_id = match user_id.trim().parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match state.app.user(&actor, user_id) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to validate jellyfin-compatible session user");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn ensure_visible_session(
    state: &ApiState,
    actor: &ActorContext,
    session_id: &str,
) -> std::result::Result<(), Response> {
    visible_session(state, actor, session_id).map(|_| ())
}

fn visible_session(
    state: &ApiState,
    actor: &ActorContext,
    session_id: &str,
) -> std::result::Result<SessionSummary, Response> {
    let session_id = parse_session_id(session_id)?;
    let sessions = state.app.sessions(actor).map_err(|error| {
        warn!(%error, "failed to validate jellyfin-compatible session visibility");
        StatusCode::BAD_REQUEST.into_response()
    })?;
    sessions
        .into_iter()
        .find(|session| session.id == session_id)
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())
}

fn parse_session_id(value: &str) -> std::result::Result<SessionId, Response> {
    value
        .trim()
        .parse()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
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

fn server_id(state: &ApiState, operation: &'static str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, operation, "failed to load server id");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

fn timestamp_to_rfc3339(timestamp_ms: u64) -> String {
    i64::try_from(timestamp_ms)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}
