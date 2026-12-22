use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::access::{AssignableRole, Role};
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::SessionAuthenticationPayload;
use volt_model::identity::user::UserAccount;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{
    AccountValidationError, CreateUserCommand, DeviceRegistration, SignInCommand,
};
use volt_server_core::identity::service::library_access::UserLibraryAccess;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

const JELLYFIN_DEFAULT_AUTH_PROVIDER_ID: &str =
    "Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider";
const JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID: &str =
    "Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider";

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AuthenticateByNameRequest {
    username: Option<String>,
    pw: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuthenticateUserQuery {
    pw: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ForgotPasswordRequest {
    entered_username: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ForgotPasswordPinRequest {
    pin: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsersQuery {
    is_hidden: Option<bool>,
    is_disabled: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateUserQuery {
    user_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateUserRequest {
    #[serde(alias = "name")]
    name: Option<String>,
    #[serde(alias = "configuration")]
    configuration: Option<serde_json::Value>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateUserConfigurationRequest {
    #[serde(flatten)]
    _configuration: serde_json::Value,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateUserByNameRequest {
    #[serde(alias = "Name")]
    name: Option<String>,
    #[serde(alias = "Password")]
    password: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateUserPolicyRequest {
    #[serde(alias = "isAdministrator")]
    is_administrator: Option<bool>,
    #[serde(alias = "isDisabled")]
    is_disabled: Option<bool>,
    #[serde(alias = "enableRemoteAccess")]
    enable_remote_access: Option<bool>,
    #[serde(alias = "enableMediaPlayback")]
    enable_media_playback: Option<bool>,
    #[serde(alias = "enableAudioPlaybackTranscoding")]
    enable_audio_playback_transcoding: Option<bool>,
    #[serde(alias = "enableVideoPlaybackTranscoding")]
    enable_video_playback_transcoding: Option<bool>,
    #[serde(alias = "enablePlaybackRemuxing")]
    enable_playback_remuxing: Option<bool>,
    #[serde(alias = "enableContentDownloading")]
    enable_content_downloading: Option<bool>,
    #[serde(alias = "enableSyncTranscoding")]
    enable_sync_transcoding: Option<bool>,
    #[serde(alias = "enableMediaConversion")]
    enable_media_conversion: Option<bool>,
    #[serde(alias = "maxActiveSessions")]
    max_active_sessions: Option<u32>,
    #[serde(alias = "enablePublicSharing")]
    enable_public_sharing: Option<bool>,
    #[serde(alias = "enableAllFolders")]
    enable_all_folders: Option<bool>,
    #[serde(alias = "enabledFolders")]
    enabled_folders: Option<Vec<LibraryId>>,
    #[serde(alias = "authenticationProviderId")]
    authentication_provider_id: Option<String>,
    #[serde(alias = "passwordResetProviderId")]
    password_reset_provider_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateUserPasswordQuery {
    user_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateUserPasswordRequest {
    #[serde(alias = "CurrentPassword")]
    current_password: Option<String>,
    #[serde(alias = "CurrentPw")]
    current_pw: Option<String>,
    #[serde(alias = "NewPw")]
    new_pw: Option<String>,
    #[serde(default, alias = "ResetPassword")]
    reset_password: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct AuthenticationResultResponse {
    user: JellyfinUserResponse,
    session_info: JellyfinSessionInfoResponse,
    access_token: String,
    server_id: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinUserResponse {
    name: String,
    server_id: String,
    server_name: String,
    id: String,
    primary_image_tag: Option<&'static str>,
    has_password: bool,
    has_configured_password: bool,
    has_configured_easy_password: bool,
    enable_auto_login: bool,
    last_login_date: Option<&'static str>,
    last_activity_date: Option<&'static str>,
    configuration: serde_json::Value,
    policy: JellyfinUserPolicyResponse,
    primary_image_aspect_ratio: Option<f64>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinUserPolicyResponse {
    is_administrator: bool,
    is_hidden: bool,
    enable_collection_management: bool,
    enable_subtitle_management: bool,
    enable_lyric_management: bool,
    is_disabled: bool,
    max_parental_rating: Option<u32>,
    max_parental_sub_rating: Option<u32>,
    blocked_tags: Vec<&'static str>,
    allowed_tags: Vec<&'static str>,
    enable_user_preference_access: bool,
    access_schedules: Vec<serde_json::Value>,
    block_unrated_items: Vec<&'static str>,
    enable_remote_control_of_other_users: bool,
    enable_shared_device_control: bool,
    enable_remote_access: bool,
    enable_live_tv_management: bool,
    enable_live_tv_access: bool,
    enable_media_playback: bool,
    enable_audio_playback_transcoding: bool,
    enable_video_playback_transcoding: bool,
    enable_playback_remuxing: bool,
    force_remote_source_transcoding: bool,
    enable_content_deletion: bool,
    enable_content_deletion_from_folders: Vec<&'static str>,
    enable_content_downloading: bool,
    enable_sync_transcoding: bool,
    enable_media_conversion: bool,
    enabled_devices: Vec<&'static str>,
    enable_all_devices: bool,
    enabled_channels: Vec<&'static str>,
    enable_all_channels: bool,
    enabled_folders: Vec<String>,
    enable_all_folders: bool,
    invalid_login_attempt_count: u32,
    login_attempts_before_lockout: i32,
    max_active_sessions: u32,
    enable_public_sharing: bool,
    blocked_media_folders: Vec<&'static str>,
    blocked_channels: Vec<&'static str>,
    remote_client_bitrate_limit: u32,
    authentication_provider_id: &'static str,
    password_reset_provider_id: &'static str,
    sync_play_access: &'static str,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinSessionInfoResponse {
    play_state: Option<serde_json::Value>,
    additional_users: Option<Vec<serde_json::Value>>,
    capabilities: Option<serde_json::Value>,
    remote_end_point: String,
    playable_media_types: Vec<&'static str>,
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
    application_version: String,
    transcoding_info: Option<serde_json::Value>,
    is_active: bool,
    supports_media_control: bool,
    supports_remote_control: bool,
    now_playing_queue: Option<Vec<serde_json::Value>>,
    has_custom_device_name: bool,
    playlist_item_id: Option<&'static str>,
    server_id: String,
    user_primary_image_tag: Option<&'static str>,
    supported_commands: Vec<&'static str>,
}

#[derive(Debug, Default)]
pub(crate) struct JellyfinAuthorization {
    pub(crate) client: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) device: Option<String>,
    pub(crate) device_id: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ForgotPasswordResponse {
    action: &'static str,
    pin_file: Option<String>,
    pin_expiration_date: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ForgotPasswordPinResponse {
    success: bool,
    users_reset: Vec<String>,
}

pub(crate) async fn authenticate_by_name_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<AuthenticateByNameRequest>,
) -> Response {
    let username = match required_string(request.username) {
        Some(username) => username,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let password = match request.pw {
        Some(password) => password,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };

    authenticate_username_response(&state, &headers, peer_addr, username, password)
}

pub(crate) async fn authenticate_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    Query(query): Query<AuthenticateUserQuery>,
) -> Response {
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let password = match query.pw {
        Some(password) => password,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let actor = state.app.system_actor();
    let user = match state.app.user(&actor, user_id) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user for authentication");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    authenticate_username_response(&state, &headers, peer_addr, user.profile.username, password)
}

fn authenticate_username_response(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
    username: String,
    password: String,
) -> Response {
    let remote_end_point = peer_addr.ip().to_string();
    let authorization = jellyfin_authorization(headers);
    let client = non_empty_or(authorization.client, "Jellyfin");
    let version = non_empty_or(authorization.version, env!("CARGO_PKG_VERSION"));
    let device_name = non_empty_or(authorization.device, "Jellyfin Client");
    let device_id = non_empty_or(authorization.device_id, volt_server_core::sign_in_guard::UNNAMED_DEVICE_ID);
    if crate::schema::client_is_blocked(
        state.app.client_for_device_id(&device_id).ok().flatten().as_ref(),
    ) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let action = volt_server_core::audit::model::ActionContext::http(is_remote_request(peer_addr))
        .from_address(peer_addr.ip());
    let factor = headers.get("x-volt-two-factor").and_then(|value|value.to_str().ok());
    let auth = match state.app.sign_in_with_factors(&action, SignInCommand {
        username: username.clone(),
        password,
        device: DeviceRegistration {
            client_device_id: device_id.clone(),
            name: device_name.clone(),
            platform: client.clone(),
        },
        request_is_remote: is_away_from_home(peer_addr),
    }, None, factor) {
        Ok(auth) => auth,
        Err(error) => {
            warn!(%username, %error, "jellyfin-compatible username authentication failed");
            return StatusCode::UNAUTHORIZED.into_response();
        }
    };

    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to load server id for jellyfin-compatible authentication");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let response = authentication_result(
        &state,
        auth,
        server_id,
        remote_end_point,
        client,
        version,
        device_name,
        device_id,
    );
    (StatusCode::OK, Json(response)).into_response()
}

/// Device details a Jellyfin client sent in its `Authorization` header, with the
/// same fallbacks password sign-in uses.
#[derive(Debug, Clone)]
pub(crate) struct CompatClientIdentity {
    pub(crate) client: String,
    pub(crate) version: String,
    pub(crate) device_name: String,
    pub(crate) device_id: String,
}

pub(crate) fn compat_client_identity(headers: &HeaderMap) -> CompatClientIdentity {
    let authorization = jellyfin_authorization(headers);
    CompatClientIdentity {
        client: non_empty_or(authorization.client, "Jellyfin"),
        version: non_empty_or(authorization.version, env!("CARGO_PKG_VERSION")),
        device_name: non_empty_or(authorization.device, "Jellyfin Client"),
        device_id: non_empty_or(authorization.device_id, volt_server_core::sign_in_guard::UNNAMED_DEVICE_ID),
    }
}

/// Signs in the device a user approved through Quick Connect and answers with a
/// Jellyfin `AuthenticationResult`.
pub(crate) fn approved_device_authentication_response(
    state: &ApiState,
    peer_addr: SocketAddr,
    user_id: UserId,
    identity: CompatClientIdentity,
) -> Response {
    let action = volt_server_core::audit::model::ActionContext::http(is_remote_request(peer_addr));
    let auth = match state.app.sign_in_approved_device(
        &action,
        user_id,
        DeviceRegistration {
            client_device_id: identity.device_id.clone(),
            name: identity.device_name.clone(),
            platform: identity.client.clone(),
        },
        is_away_from_home(peer_addr),
    ) {
        Ok(auth) => auth,
        Err(error) => {
            warn!(%user_id, %error, "quick connect sign-in failed");
            return StatusCode::UNAUTHORIZED.into_response();
        }
    };
    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to load server id for quick connect authentication");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let response = authentication_result(
        &state,
        auth,
        server_id,
        peer_addr.ip().to_string(),
        identity.client,
        identity.version,
        identity.device_name,
        identity.device_id,
    );
    (StatusCode::OK, Json(response)).into_response()
}

pub(crate) async fn forgot_password_handler(
    Json(request): Json<ForgotPasswordRequest>,
) -> Response {
    if required_string(request.entered_username).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    (
        StatusCode::OK,
        Json(ForgotPasswordResponse {
            action: "ContactAdmin",
            pin_file: None,
            pin_expiration_date: None,
        }),
    )
        .into_response()
}

pub(crate) async fn forgot_password_pin_handler(
    Json(request): Json<ForgotPasswordPinRequest>,
) -> Response {
    if required_string(request.pin).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    (
        StatusCode::OK,
        Json(ForgotPasswordPinResponse {
            success: false,
            users_reset: Vec::new(),
        }),
    )
        .into_response()
}

pub(crate) async fn users_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UsersQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let users = match state.app.users(&actor) {
        Ok(users) => users,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible users");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let server_id = match server_id(&state, "jellyfin-compatible users list") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(jellyfin_users(&state, users, &server_id, &query)),
    )
        .into_response()
}

pub(crate) async fn update_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UpdateUserQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: UpdateUserRequest = match required_json_body(&body, "update user") {
        Ok(request) => request,
        Err(response) => return response,
    };
    let user_id = match requested_or_actor_user_id(&actor, query.user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };

    update_user_response(&state, &actor, user_id, request)
}

pub(crate) async fn legacy_update_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: UpdateUserRequest = match required_json_body(&body, "legacy update user") {
        Ok(request) => request,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    update_user_response(&state, &actor, user_id, request)
}

pub(crate) async fn update_user_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UpdateUserQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) =
        required_json_body::<UpdateUserConfigurationRequest>(&body, "update user configuration")
    {
        return response;
    };
    let user_id = match requested_or_actor_user_id(&actor, query.user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };

    update_user_configuration_response(&state, &actor, user_id)
}

pub(crate) async fn legacy_update_user_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = required_json_body::<UpdateUserConfigurationRequest>(
        &body,
        "legacy update user configuration",
    ) {
        return response;
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    update_user_configuration_response(&state, &actor, user_id)
}

pub(crate) async fn create_user_by_name_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: CreateUserByNameRequest = match required_json_body(&body, "create user by name") {
        Ok(request) => request,
        Err(response) => return response,
    };
    let username = match required_string(request.name) {
        Some(username) => username,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let password = match required_string(request.password) {
        Some(password) => password,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let user = match state.app.create_user(CreateUserCommand {
        username: username.clone(),
        display_name: username,
        password,
        role: AssignableRole::User,
    }) {
        Ok(user) => user,
        Err(error) => {
            warn!(%error, "failed to create jellyfin-compatible user");
            return account_error_response(&error, StatusCode::BAD_REQUEST);
        }
    };
    if let Err(error) = state.app.share_all_libraries(&actor, user.id) {
        warn!(%error, user_id = %user.id, "failed to share libraries with new user");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let user = match state.app.user(&actor, user.id) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(error) => {
            warn!(%error, user_id = %user.id, "failed to load newly-created jellyfin-compatible user");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let server_id = match server_id(&state, "jellyfin-compatible create user") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(jellyfin_user(&state, &user, &server_id))).into_response()
}

pub(crate) async fn update_password_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UpdateUserPasswordQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: UpdateUserPasswordRequest = match required_json_body(&body, "update user password")
    {
        Ok(request) => request,
        Err(response) => return response,
    };
    let user_id = match requested_or_actor_user_id(&actor, query.user_id) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };

    update_password_response(&state, actor, user_id, request)
}

pub(crate) async fn legacy_update_password_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: UpdateUserPasswordRequest =
        match required_json_body(&body, "legacy update user password") {
            Ok(request) => request,
            Err(response) => return response,
        };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    update_password_response(&state, actor, user_id, request)
}

pub(crate) async fn update_user_policy_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: UpdateUserPolicyRequest = match required_json_body(&body, "update user policy") {
        Ok(request) => request,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Err(response) = validate_policy_provider_ids(&request) {
        return response;
    }
    let mut user = match state.app.user(&actor, user_id) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user for policy update");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    if request.is_disabled == Some(true) && user.profile.role == Role::Admin {
        return StatusCode::FORBIDDEN.into_response();
    }

    if let Some(is_administrator) = request.is_administrator {
        let role = if is_administrator {
            AssignableRole::Admin
        } else {
            AssignableRole::User
        };
        if is_administrator != (user.profile.role == Role::Admin) {
            user = match state.app.set_user_role(&actor, user_id, role) {
                Ok(user) => user,
                Err(error) => {
                    warn!(%error, %user_id, "failed to update jellyfin-compatible user role");
                    return StatusCode::FORBIDDEN.into_response();
                }
            };
        }
    }

    if let Some(disabled) = request.is_disabled {
        if disabled != user.profile.disabled {
            user = match state.app.set_user_disabled(&actor, user_id, disabled) {
                Ok(user) => user,
                Err(error) => {
                    warn!(%error, %user_id, "failed to update jellyfin-compatible user disabled state");
                    return StatusCode::FORBIDDEN.into_response();
                }
            };
        }
    }

    // Administrators always have every library.
    let access = match (request.enable_all_folders, &request.enabled_folders) {
        _ if user.profile.role == Role::Admin => None,
        (Some(true), _) => Some(UserLibraryAccess::All),
        (Some(false), Some(folders)) => Some(UserLibraryAccess::selected(folders.iter().copied())),
        _ => None,
    };
    if let Some(access) = access
        && state.app.account_library_access(&user).ok().as_ref() != Some(&access)
    {
        let action = state
            .app
            .http_action_context(is_remote_request(peer_addr));
        if let Err(error) =
            state
                .app
                .set_user_library_access_with_action(&action, &actor, user_id, access)
        {
            warn!(%error, %user_id, "failed to update jellyfin-compatible library access");
            return StatusCode::BAD_REQUEST.into_response();
        }
    }

    let policy = jellyfin_user_policy_update(&user, &request);
    if policy != user.policy {
        if let Err(error) = state.app.set_user_policy(&actor, user_id, policy) {
            warn!(%error, %user_id, "failed to update jellyfin-compatible user policy");
            return StatusCode::FORBIDDEN.into_response();
        }
    }

    StatusCode::NO_CONTENT.into_response()
}

/// The people a Jellyfin app offers on its sign-in screen. Nobody is signed in yet, so
/// this never says who has an account; apps then ask for the username.
pub(crate) async fn public_users_handler() -> Response {
    (StatusCode::OK, Json(serde_json::json!([]))).into_response()
}

pub(crate) async fn current_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(viewer) = state.app.viewer(&actor) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let server_id = match server_id(&state, "jellyfin-compatible current user") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(jellyfin_user(&state, &viewer, &server_id))).into_response()
}

pub(crate) async fn delete_user_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    match state.app.delete_user(&actor, user_id) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to delete jellyfin-compatible user");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub(crate) async fn user_by_id_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let user = match state.app.user(&actor, user_id) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let server_id = match server_id(&state, "jellyfin-compatible user by id") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(jellyfin_user(&state, &user, &server_id))).into_response()
}

fn authentication_result(
    state: &ApiState,
    auth: SessionAuthenticationPayload,
    server_id: String,
    remote_end_point: String,
    client: String,
    version: String,
    device_name: String,
    client_device_id: String,
) -> AuthenticationResultResponse {
    // Jellyfin apps keep this one token and never renew it.
    let access_token = state
        .app
        .lasting_access_token(&auth)
        .unwrap_or_else(|error| {
            warn!(%error, "failed to issue a lasting sign-in for a jellyfin-compatible app");
            auth.access_token.clone()
        });
    AuthenticationResultResponse {
        user: jellyfin_user(state, &auth.viewer, &server_id),
        session_info: jellyfin_session_info(
            &auth,
            &server_id,
            remote_end_point,
            client,
            version,
            device_name,
            client_device_id,
        ),
        access_token,
        server_id,
    }
}

fn jellyfin_user(state: &ApiState, viewer: &UserAccount, server_id: &str) -> JellyfinUserResponse {
    JellyfinUserResponse {
        name: viewer.profile.username.clone(),
        server_id: server_id.to_string(),
        server_name: "Volt".to_string(),
        id: jellyfin_guid_string(&viewer.profile.id),
        primary_image_tag: None,
        has_password: true,
        has_configured_password: true,
        has_configured_easy_password: false,
        enable_auto_login: false,
        last_login_date: None,
        last_activity_date: None,
        configuration: jellyfin_user_configuration(),
        policy: jellyfin_user_policy(state, viewer),
        primary_image_aspect_ratio: None,
    }
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn jellyfin_user_configuration() -> serde_json::Value {
    serde_json::json!({
        "AudioLanguagePreference": null,
        "PlayDefaultAudioTrack": true,
        "SubtitleLanguagePreference": null,
        "DisplayMissingEpisodes": false,
        "GroupedFolders": [],
        "SubtitleMode": "Default",
        "DisplayCollectionsView": false,
        "EnableLocalPassword": false,
        "OrderedViews": [],
        "LatestItemsExcludes": [],
        "MyMediaExcludes": [],
        "HidePlayedInLatest": true,
        "RememberAudioSelections": true,
        "RememberSubtitleSelections": true,
        "EnableNextEpisodeAutoPlay": true,
        "CastReceiverId": null
    })
}

fn jellyfin_users(
    state: &ApiState,
    users: Vec<UserAccount>,
    server_id: &str,
    query: &UsersQuery,
) -> Vec<JellyfinUserResponse> {
    if query.is_hidden == Some(true) {
        return Vec::new();
    }

    let mut users = users
        .into_iter()
        .filter(|user| {
            query
                .is_disabled
                .is_none_or(|is_disabled| user.profile.disabled == is_disabled)
        })
        .map(|user| jellyfin_user(state, &user, server_id))
        .collect::<Vec<_>>();
    users.sort_by(|left, right| left.name.cmp(&right.name));
    users
}

fn jellyfin_user_policy(state: &ApiState, viewer: &UserAccount) -> JellyfinUserPolicyResponse {
    let is_administrator = viewer.profile.role == Role::Admin;
    let access = state
        .app
        .account_library_access(viewer)
        .unwrap_or_else(|error| {
            warn!(%error, "failed to read library access for a jellyfin-compatible user");
            UserLibraryAccess::selected([])
        });

    JellyfinUserPolicyResponse {
        is_administrator,
        is_hidden: false,
        enable_collection_management: false,
        enable_subtitle_management: false,
        enable_lyric_management: false,
        is_disabled: viewer.profile.disabled,
        max_parental_rating: None,
        max_parental_sub_rating: None,
        blocked_tags: Vec::new(),
        allowed_tags: Vec::new(),
        enable_user_preference_access: true,
        access_schedules: Vec::new(),
        block_unrated_items: Vec::new(),
        enable_remote_control_of_other_users: is_administrator,
        enable_shared_device_control: true,
        enable_remote_access: viewer.policy.remote_access_allowed,
        enable_live_tv_management: true,
        enable_live_tv_access: true,
        enable_media_playback: viewer.policy.playback_allowed,
        enable_audio_playback_transcoding: viewer.policy.transcoding_allowed,
        enable_video_playback_transcoding: viewer.policy.transcoding_allowed,
        enable_playback_remuxing: viewer.policy.playback_allowed,
        force_remote_source_transcoding: false,
        enable_content_deletion: false,
        enable_content_deletion_from_folders: Vec::new(),
        enable_content_downloading: viewer.policy.download_allowed,
        enable_sync_transcoding: viewer.policy.transcoding_allowed,
        enable_media_conversion: viewer.policy.transcoding_allowed,
        enabled_devices: Vec::new(),
        enable_all_devices: true,
        enabled_channels: Vec::new(),
        enable_all_channels: true,
        enabled_folders: access
            .library_ids()
            .into_iter()
            .map(jellyfin_guid_string)
            .collect(),
        enable_all_folders: access.is_all(),
        invalid_login_attempt_count: 0,
        login_attempts_before_lockout: -1,
        max_active_sessions: viewer.policy.max_active_sessions.unwrap_or_default(),
        enable_public_sharing: viewer.policy.download_allowed,
        blocked_media_folders: Vec::new(),
        blocked_channels: Vec::new(),
        remote_client_bitrate_limit: 0,
        authentication_provider_id: JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
        password_reset_provider_id: JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID,
        sync_play_access: "CreateAndJoinGroups",
    }
}

fn update_user_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    request: UpdateUserRequest,
) -> Response {
    if !actor.is_system && !actor.is_admin() {
        return StatusCode::FORBIDDEN.into_response();
    }

    let username = match required_string(request.name) {
        Some(username) => username,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let user = match state.app.user(actor, user_id) {
        Ok(Some(user)) => user,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user for update");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let _configuration = request.configuration;
    if username == user.profile.username {
        return StatusCode::NO_CONTENT.into_response();
    }

    match state.app.set_user_name(actor, user_id, &username) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to update jellyfin-compatible user");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn update_user_configuration_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
) -> Response {
    if actor
        .user_id()
        .is_some_and(|actor_user_id| actor_user_id == user_id)
    {
        return StatusCode::NO_CONTENT.into_response();
    }
    if !actor.is_system && !actor.is_admin() {
        return StatusCode::FORBIDDEN.into_response();
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user for configuration update");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

fn update_password_response(
    state: &ApiState,
    actor: ActorContext,
    user_id: UserId,
    request: UpdateUserPasswordRequest,
) -> Response {
    if request.reset_password {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let current_password =
        required_string(request.current_pw).or_else(|| required_string(request.current_password));
    let new_password = match required_string(request.new_pw) {
        Some(new_password) => new_password,
        None => return StatusCode::BAD_REQUEST.into_response(),
    };
    let is_self = actor
        .user_id()
        .is_some_and(|actor_user_id| actor_user_id == user_id);
    if !is_self && !actor.is_system && !actor.is_admin() {
        return StatusCode::FORBIDDEN.into_response();
    }

    if is_self {
        let current_password = match current_password {
            Some(current_password) => current_password,
            None => return StatusCode::BAD_REQUEST.into_response(),
        };
        return match state
            .app
            .change_my_password(&actor, &current_password, &new_password)
        {
            Ok(_) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => {
                warn!(%error, %user_id, "failed to update jellyfin-compatible current user password");
                account_error_response(&error, StatusCode::FORBIDDEN)
            }
        };
    }

    match state.app.user(&actor, user_id) {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to load jellyfin-compatible user for password update");
            return StatusCode::FORBIDDEN.into_response();
        }
    }

    match state.app.set_user_password(&actor, user_id, &new_password) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, %user_id, "failed to update jellyfin-compatible user password");
            account_error_response(&error, StatusCode::FORBIDDEN)
        }
    }
}

/// Says what is wrong with a username or password the server refuses, and answers
/// `otherwise` to anything else.
pub(crate) fn account_error_response(error: &anyhow::Error, otherwise: StatusCode) -> Response {
    match error.downcast_ref::<AccountValidationError>() {
        Some(refused) => (StatusCode::BAD_REQUEST, refused.to_string()).into_response(),
        None => otherwise.into_response(),
    }
}

fn requested_or_actor_user_id(
    actor: &ActorContext,
    user_id: Option<String>,
) -> std::result::Result<UserId, Response> {
    match user_id {
        Some(user_id) => user_id
            .parse::<UserId>()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::BAD_REQUEST.into_response()),
    }
}

fn jellyfin_user_policy_update(
    viewer: &UserAccount,
    request: &UpdateUserPolicyRequest,
) -> UserPolicy {
    UserPolicy {
        remote_access_allowed: request
            .enable_remote_access
            .unwrap_or(viewer.policy.remote_access_allowed),
        playback_allowed: first_present(
            [
                request.enable_media_playback,
                request.enable_playback_remuxing,
            ],
            viewer.policy.playback_allowed,
        ),
        download_allowed: first_present(
            [
                request.enable_content_downloading,
                request.enable_public_sharing,
            ],
            viewer.policy.download_allowed,
        ),
        transcoding_allowed: all_present_enabled(
            [
                request.enable_audio_playback_transcoding,
                request.enable_video_playback_transcoding,
                request.enable_sync_transcoding,
                request.enable_media_conversion,
            ],
            viewer.policy.transcoding_allowed,
        ),
        max_active_sessions: request
            .max_active_sessions
            .map(|sessions| if sessions == 0 { None } else { Some(sessions) })
            .unwrap_or(viewer.policy.max_active_sessions),
    }
}

fn validate_policy_provider_ids(request: &UpdateUserPolicyRequest) -> Result<(), Response> {
    if !has_required_value(request.authentication_provider_id.as_deref())
        || !has_required_value(request.password_reset_provider_id.as_deref())
    {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    Ok(())
}

fn has_required_value(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
}

fn first_present<const N: usize>(values: [Option<bool>; N], fallback: bool) -> bool {
    values.into_iter().flatten().next().unwrap_or(fallback)
}

fn all_present_enabled<const N: usize>(values: [Option<bool>; N], fallback: bool) -> bool {
    let mut saw_value = false;
    for value in values.into_iter().flatten() {
        saw_value = true;
        if !value {
            return false;
        }
    }
    saw_value || fallback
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

fn server_id(state: &ApiState, operation: &'static str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, operation, "failed to load server id");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

fn jellyfin_session_info(
    auth: &SessionAuthenticationPayload,
    server_id: &str,
    remote_end_point: String,
    client: String,
    version: String,
    device_name: String,
    client_device_id: String,
) -> JellyfinSessionInfoResponse {
    let last_seen_at = timestamp_to_rfc3339(auth.session.last_seen_at.0);

    JellyfinSessionInfoResponse {
        play_state: None,
        additional_users: None,
        capabilities: None,
        remote_end_point,
        playable_media_types: vec!["Video", "Audio", "Photo"],
        id: auth.session.id.to_string(),
        user_id: jellyfin_guid_string(auth.session.user_id),
        user_name: auth.viewer.profile.username.clone(),
        client,
        last_activity_date: last_seen_at.clone(),
        last_playback_check_in: last_seen_at,
        last_paused_date: None,
        device_name,
        device_type: None,
        now_playing_item: None,
        now_viewing_item: None,
        device_id: client_device_id,
        application_version: version,
        transcoding_info: None,
        is_active: !auth.session.revoked,
        supports_media_control: false,
        supports_remote_control: false,
        now_playing_queue: None,
        has_custom_device_name: false,
        playlist_item_id: None,
        server_id: server_id.to_string(),
        user_primary_image_tag: None,
        supported_commands: Vec::new(),
    }
}

pub(crate) fn jellyfin_authorization(headers: &HeaderMap) -> JellyfinAuthorization {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(parse_jellyfin_authorization)
        .unwrap_or_default()
}

fn parse_jellyfin_authorization(value: &str) -> JellyfinAuthorization {
    let params = media_browser_params(value.trim());
    let parsed = parse_auth_params(params);

    JellyfinAuthorization {
        client: parsed.get("client").cloned(),
        version: parsed.get("version").cloned(),
        device: parsed.get("device").cloned(),
        device_id: parsed.get("deviceid").cloned(),
    }
}

fn media_browser_params(value: &str) -> &str {
    const SCHEME: &str = "MediaBrowser";

    if value.len() >= SCHEME.len() && value.get(..SCHEME.len()).is_some_and(|scheme| scheme.eq_ignore_ascii_case(SCHEME)) {
        value[SCHEME.len()..].trim()
    } else {
        value
    }
}

fn parse_auth_params(value: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();

    for segment in auth_param_segments(value) {
        let Some((key, value)) = segment.trim().split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = unquote_auth_value(value.trim());
        if !key.is_empty() && !value.trim().is_empty() {
            params.insert(key, value);
        }
    }

    params
}

fn auth_param_segments(value: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut in_quote = false;
    let mut escaped = false;

    for (index, character) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }

        match character {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            ',' if !in_quote => {
                segments.push(&value[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }

    segments.push(&value[start..]);
    segments
}

fn unquote_auth_value(value: &str) -> String {
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return value.to_string();
    }

    let mut output = String::new();
    let mut escaped = false;

    for character in value[1..value.len() - 1].chars() {
        if escaped {
            output.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else {
            output.push(character);
        }
    }

    if escaped {
        output.push('\\');
    }

    output
}

fn required_string(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn required_json_body<T>(body: &[u8], label: &'static str) -> std::result::Result<T, Response>
where
    T: DeserializeOwned,
{
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, label, "failed to parse jellyfin-compatible user body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn non_empty_or(value: Option<String>, fallback: &str) -> String {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn timestamp_to_rfc3339(timestamp_ms: u64) -> String {
    i64::try_from(timestamp_ms)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}
