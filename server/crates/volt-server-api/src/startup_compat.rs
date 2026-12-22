use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::warn;
use volt_model::identity::user::UserAccount;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};
use crate::users::account_error_response;

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct StartupConfigurationResponse {
    server_name: String,
    #[serde(rename = "UICulture")]
    ui_culture: String,
    metadata_country_code: String,
    preferred_metadata_language: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct StartupConfigurationRequest {
    #[serde(alias = "serverName")]
    server_name: Option<String>,
    #[serde(rename = "UICulture", alias = "UiCulture", alias = "uiCulture")]
    ui_culture: Option<String>,
    #[serde(alias = "metadataCountryCode")]
    metadata_country_code: Option<String>,
    #[serde(alias = "preferredMetadataLanguage")]
    preferred_metadata_language: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct StartupRemoteAccessRequest {
    #[serde(alias = "enableRemoteAccess")]
    enable_remote_access: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct StartupUserRequest {
    #[serde(alias = "name")]
    name: Option<String>,
    #[serde(alias = "password")]
    password: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct StartupUserResponse {
    name: String,
    password: Option<String>,
}

pub(crate) async fn configuration_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let configuration = match startup_configuration(&state, &actor) {
        Ok(configuration) => configuration,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(configuration)).into_response()
}

pub(crate) async fn configuration_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: StartupConfigurationRequest =
        match required_json_body(&body, "startup configuration") {
            Ok(request) => request,
            Err(response) => return response,
        };

    save_system_configuration_patch(
        &state,
        &actor,
        [
            ("ServerName", json!(request.server_name.unwrap_or_default())),
            ("UICulture", json!(request.ui_culture.unwrap_or_default())),
            (
                "MetadataCountryCode",
                json!(request.metadata_country_code.unwrap_or_default()),
            ),
            (
                "PreferredMetadataLanguage",
                json!(request.preferred_metadata_language.unwrap_or_default()),
            ),
        ],
        "startup configuration",
    )
}

pub(crate) async fn remote_access_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: StartupRemoteAccessRequest =
        match required_json_body(&body, "startup remote access") {
            Ok(request) => request,
            Err(response) => return response,
        };
    save_system_configuration_patch(
        &state,
        &actor,
        [("EnableRemoteAccess", json!(request.enable_remote_access))],
        "startup remote access",
    )
}

pub(crate) async fn user_get_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let setup_open = match setup_open(&state) {
        Ok(open) => open,
        Err(response) => return response,
    };
    let name = if setup_open {
        "owner".to_string()
    } else {
        match state.app.users(&actor) {
            Ok(mut users) => {
                users.sort_by(|left, right| left.profile.username.cmp(&right.profile.username));
                match users.into_iter().next() {
                    Some(user) => user.profile.username,
                    None => return StatusCode::NOT_FOUND.into_response(),
                }
            }
            Err(error) => {
                warn!(%error, "failed to load jellyfin-compatible startup user");
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    };

    (
        StatusCode::OK,
        Json(StartupUserResponse {
            name,
            password: None,
        }),
    )
        .into_response()
}

pub(crate) async fn user_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: StartupUserRequest = match required_json_body(&body, "startup user") {
        Ok(request) => request,
        Err(response) => return response,
    };
    let setup_open = match setup_open(&state) {
        Ok(open) => open,
        Err(response) => return response,
    };
    let Some(password) = normalized_value(request.password.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let username = normalized_value(request.name.as_deref()).unwrap_or("owner");
    if !setup_open {
        return update_existing_startup_user(&state, &actor, username, password);
    }

    match state.app.bootstrap_owner(username, username, password) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to bootstrap owner from jellyfin-compatible startup user");
            account_error_response(&error, StatusCode::BAD_REQUEST)
        }
    }
}

/// Volt has nothing left to do here; like the other setup routes it only answers the
/// server computer during setup, and administrators afterwards.
pub(crate) async fn complete_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => response,
    }
}

fn update_existing_startup_user(
    state: &ApiState,
    actor: &ActorContext,
    username: &str,
    password: &str,
) -> Response {
    let user = match first_startup_user(state, actor) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    // Checked first, so that a refused password does not leave only the name changed.
    if let Err(error) = state.app.check_new_password(password, username) {
        return account_error_response(&error.into(), StatusCode::BAD_REQUEST);
    }
    if !username.eq_ignore_ascii_case(&user.profile.username)
        && let Err(error) = state.app.set_user_name(actor, user.profile.id, username)
    {
        warn!(%error, "failed to rename jellyfin-compatible startup user");
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state
        .app
        .set_startup_user_password(actor, user.profile.id, password)
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible startup user password");
            account_error_response(&error, StatusCode::BAD_REQUEST)
        }
    }
}

fn startup_configuration(
    state: &ApiState,
    actor: &ActorContext,
) -> std::result::Result<StartupConfigurationResponse, Response> {
    let mut configuration = default_startup_configuration(state);
    let override_value = system_configuration_override(state, actor, "startup configuration")?;
    if let Some(Value::Object(override_value)) = override_value {
        if let Some(value) = string_override(&override_value, "ServerName") {
            configuration.server_name = value;
        }
        if let Some(value) = string_override(&override_value, "UICulture") {
            configuration.ui_culture = value;
        }
        if let Some(value) = string_override(&override_value, "MetadataCountryCode") {
            configuration.metadata_country_code = value;
        }
        if let Some(value) = string_override(&override_value, "PreferredMetadataLanguage") {
            configuration.preferred_metadata_language = value;
        }
    }
    Ok(configuration)
}

fn default_startup_configuration(state: &ApiState) -> StartupConfigurationResponse {
    let config = state.app.config();
    StartupConfigurationResponse {
        server_name: "Volt".to_string(),
        ui_culture: "en-US".to_string(),
        metadata_country_code: "US".to_string(),
        preferred_metadata_language: metadata_language(&config.smg_default_language),
    }
}

fn save_system_configuration_patch<const N: usize>(
    state: &ApiState,
    actor: &ActorContext,
    entries: [(&'static str, Value); N],
    label: &'static str,
) -> Response {
    let mut body = match system_configuration_override(state, actor, label) {
        Ok(Some(Value::Object(body))) => body,
        Ok(_) => Map::new(),
        Err(response) => return response,
    };
    for (key, value) in entries {
        body.insert(key.to_string(), value);
    }

    state
        .app
        .save_configuration_override(actor, "system", Value::Object(body))
        .map(|_| StatusCode::NO_CONTENT.into_response())
        .unwrap_or_else(|error| {
            warn!(%error, label = %label, "failed to save jellyfin-compatible startup configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn system_configuration_override(
    state: &ApiState,
    actor: &ActorContext,
    label: &'static str,
) -> std::result::Result<Option<Value>, Response> {
    state
        .app
        .configuration_override(actor, "system")
        .map_err(|error| {
            warn!(%error, label = %label, "failed to load jellyfin-compatible startup configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn string_override(body: &Map<String, Value>, key: &str) -> Option<String> {
    body.get(key).and_then(Value::as_str).map(ToOwned::to_owned)
}

fn first_startup_user(
    state: &ApiState,
    actor: &ActorContext,
) -> std::result::Result<Option<UserAccount>, Response> {
    let mut users = state.app.users(actor).map_err(|error| {
        warn!(%error, "failed to load jellyfin-compatible startup users");
        StatusCode::FORBIDDEN.into_response()
    })?;
    users.sort_by(|left, right| left.profile.username.cmp(&right.profile.username));
    Ok(users.into_iter().next())
}

fn setup_open(state: &ApiState) -> std::result::Result<bool, Response> {
    state.app.owner_bootstrap_allowed().map_err(|error| {
        warn!(%error, "failed to resolve first-time setup state for startup routes");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

fn first_setup_or_admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    match setup_open(state) {
        // First-run setup is only open to the operator on the server itself.
        Ok(true) if !is_remote_request(peer_addr) => return Ok(state.app.system_actor()),
        Ok(true) => return Err(StatusCode::FORBIDDEN.into_response()),
        Ok(false) => {}
        Err(response) => return Err(response),
    }

    admin_actor(state, headers, peer_addr)
}

fn admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(actor)
}

fn metadata_language(language: &str) -> String {
    let trimmed = language.trim();
    if trimmed.len() >= 2 {
        trimmed.chars().take(2).collect()
    } else {
        "en".to_string()
    }
}

fn normalized_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn required_json_body<T>(body: &[u8], label: &'static str) -> std::result::Result<T, Response>
where
    T: DeserializeOwned,
{
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, label, "failed to parse jellyfin-compatible startup body");
        StatusCode::BAD_REQUEST.into_response()
    })
}
