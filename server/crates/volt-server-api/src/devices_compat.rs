use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tracing::warn;
use volt_model::devices::capability::{DeviceCapability, DeviceClientCapabilities};
use volt_model::devices::device::DeviceProfile;
use volt_model::identity::ids::{DeviceId, UserId};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DevicesQuery {
    #[serde(default, alias = "UserId")]
    user_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceIdQuery {
    #[serde(default, alias = "Id")]
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct DeviceOptionsRequest {
    #[serde(default, alias = "customName")]
    custom_name: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct DevicesResponse {
    items: Vec<DeviceInfoResponse>,
    total_record_count: usize,
    start_index: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct DeviceInfoResponse {
    name: String,
    custom_name: Option<String>,
    access_token: Option<String>,
    id: String,
    last_user_name: Option<String>,
    app_name: Option<String>,
    app_version: Option<String>,
    last_user_id: Option<String>,
    date_last_activity: Option<String>,
    capabilities: ClientCapabilitiesResponse,
    icon_url: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct DeviceOptionsResponse {
    id: i32,
    device_id: String,
    custom_name: Option<String>,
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

pub(crate) async fn devices_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<DevicesQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }

    let mut devices = match state.app.devices(&actor) {
        Ok(devices) => devices,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible devices");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    devices.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.to_string().cmp(&right.id.to_string()))
    });
    let items = devices
        .into_iter()
        .map(device_info_response)
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(DevicesResponse {
            total_record_count: items.len(),
            items,
            start_index: 0,
        }),
    )
        .into_response()
}

pub(crate) async fn device_info_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<DeviceIdQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let device = match device_for_query(&state, &actor, query.id.as_deref()) {
        Ok(Some(device)) => device,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    (StatusCode::OK, Json(device_info_response(device))).into_response()
}

pub(crate) async fn device_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<DeviceIdQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let device = match device_for_query(&state, &actor, query.id.as_deref()) {
        Ok(Some(device)) => device,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    (StatusCode::OK, Json(device_options_response(&device))).into_response()
}

pub(crate) async fn update_device_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<DeviceIdQuery>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request = match device_options_request_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let device_id = match parse_required_device_id(query.id.as_deref()) {
        Ok(device_id) => device_id,
        Err(response) => return response,
    };
    let custom_name = request.custom_name.as_deref().and_then(normalized_string);
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state
        .app
        .set_device_custom_name_with_action(&action, &actor, device_id, custom_name)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, %device_id, "failed to update jellyfin-compatible device options");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn device_options_request_body(body: &[u8]) -> std::result::Result<DeviceOptionsRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible device options body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

pub(crate) async fn delete_devices_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let device_ids = device_delete_ids(raw_query.as_deref());
    if device_ids.is_empty() {
        return StatusCode::NO_CONTENT.into_response();
    }
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    for device_id in device_ids {
        let parsed = match parse_required_device_id(Some(&device_id)) {
            Ok(device_id) => device_id,
            Err(response) => return response,
        };
        match device_for_query(&state, &actor, Some(&device_id)) {
            Ok(Some(_)) => {}
            Ok(None) => return StatusCode::BAD_REQUEST.into_response(),
            Err(response) => return response,
        }
        if let Err(error) = state.app.delete_device_with_action(&action, &actor, parsed) {
            warn!(%error, %parsed, "failed to delete jellyfin-compatible device");
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

fn device_for_query(
    state: &ApiState,
    actor: &ActorContext,
    device_id: Option<&str>,
) -> std::result::Result<Option<DeviceProfile>, Response> {
    let device_id = parse_required_device_id(device_id)?;
    let devices = state.app.devices(actor).map_err(|error| {
        warn!(%error, %device_id, "failed to load jellyfin-compatible device");
        StatusCode::FORBIDDEN.into_response()
    })?;
    Ok(devices.into_iter().find(|device| device.id == device_id))
}

fn parse_required_device_id(device_id: Option<&str>) -> std::result::Result<DeviceId, Response> {
    normalized_query_value(device_id)
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?
        .parse::<DeviceId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<(), Response> {
    let Some(user_id) = normalized_query_value(requested_user_id) else {
        return Ok(());
    };
    let user_id = user_id
        .parse::<UserId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    if actor.is_system || actor.user_id() == Some(user_id) {
        return Ok(());
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible devices");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn device_info_response(device: DeviceProfile) -> DeviceInfoResponse {
    let capabilities = client_capabilities_response(&device);
    let icon_url = device
        .client_capabilities
        .as_ref()
        .and_then(|capabilities| capabilities.icon_url.clone());
    DeviceInfoResponse {
        name: device.name.clone(),
        custom_name: device.custom_name.clone(),
        access_token: None,
        id: device.id.to_string(),
        last_user_name: None,
        app_name: Some(device.platform),
        app_version: None,
        last_user_id: None,
        date_last_activity: None,
        capabilities,
        icon_url,
    }
}

fn device_options_response(device: &DeviceProfile) -> DeviceOptionsResponse {
    DeviceOptionsResponse {
        id: 0,
        device_id: device.id.to_string(),
        custom_name: device.custom_name.clone(),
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
    ClientCapabilitiesResponse {
        playable_media_types: if capabilities.iter().any(|capability| {
            matches!(
                capability,
                DeviceCapability::BrowserPlayback | DeviceCapability::NativePlayback
            )
        }) {
            vec!["Video".to_string(), "Audio".to_string()]
        } else {
            Vec::new()
        },
        supported_commands: Vec::new(),
        supports_media_control: capabilities.iter().any(|capability| {
            matches!(
                capability,
                DeviceCapability::BrowserPlayback | DeviceCapability::NativePlayback
            )
        }),
        supports_persistent_identifier: true,
        device_profile: None,
        app_store_url: None,
        icon_url: None,
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalized_string(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() { None } else { Some(value) }
}

fn device_delete_ids(raw_query: Option<&str>) -> Vec<String> {
    let Some(raw_query) = raw_query else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case("id") {
            continue;
        }
        ids.extend(comma_delimited_values(&value));
    }
    ids
}

fn comma_delimited_values(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
