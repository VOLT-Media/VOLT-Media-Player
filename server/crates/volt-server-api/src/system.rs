use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use sysinfo::Disks;
use tracing::warn;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

const SYSTEM_PING_SERVER_NAME: &str = "Volt";
const SYSTEM_PRODUCT_NAME: &str = "Volt";

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PublicSystemInfoResponse {
    local_address: String,
    server_name: &'static str,
    version: &'static str,
    product_name: &'static str,
    operating_system: &'static str,
    id: String,
    startup_wizard_completed: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SystemInfoResponse {
    #[serde(flatten)]
    public: PublicSystemInfoResponse,
    operating_system_display_name: &'static str,
    package_name: Option<&'static str>,
    has_pending_restart: bool,
    is_shutting_down: bool,
    supports_library_monitor: bool,
    web_socket_port_number: u16,
    completed_installations: Vec<serde_json::Value>,
    can_self_restart: bool,
    can_launch_web_browser: bool,
    program_data_path: Option<String>,
    web_path: Option<String>,
    items_by_name_path: Option<String>,
    cache_path: Option<String>,
    log_path: Option<String>,
    internal_metadata_path: Option<String>,
    transcoding_temp_path: Option<String>,
    cast_receiver_applications: Vec<serde_json::Value>,
    has_update_available: bool,
    encoder_location: &'static str,
    system_architecture: &'static str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct UtcTimeResponse {
    request_reception_time: String,
    response_transmission_time: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct EndpointInfoResponse {
    is_local: bool,
    is_in_network: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SystemStorageResponse {
    program_data_folder: FolderStorageResponse,
    web_folder: FolderStorageResponse,
    image_cache_folder: FolderStorageResponse,
    cache_folder: FolderStorageResponse,
    log_folder: FolderStorageResponse,
    internal_metadata_folder: FolderStorageResponse,
    transcoding_temp_folder: FolderStorageResponse,
    libraries: Vec<LibraryStorageResponse>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryStorageResponse {
    id: String,
    name: String,
    folders: Vec<FolderStorageResponse>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct FolderStorageResponse {
    path: String,
    free_space: u64,
    used_space: u64,
    storage_type: Option<String>,
    device_id: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogFileQuery {
    #[serde(alias = "Name")]
    name: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LogFileResponse {
    name: String,
    size: u64,
    date_created: String,
    date_modified: String,
}

pub(crate) async fn ping_handler() -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/plain; charset=utf-8")],
        SYSTEM_PING_SERVER_NAME,
    )
        .into_response()
}

pub(crate) async fn restart_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if let Err(response) = require_local_or_admin(&state, &headers, peer_addr) {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn shutdown_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if let Err(response) = require_admin(&state, &headers, peer_addr) {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn public_info_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Response {
    match public_system_info(&state, &headers) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn info_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let startup_allowed = match state.app.owner_bootstrap_allowed() {
        Ok(allowed) => allowed,
        Err(error) => {
            warn!(%error, "failed to resolve system info startup state");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    // Server folder locations are for administrators (or the operator during
    // first-run setup on the server itself), not for every signed-in viewer.
    let show_paths = if startup_allowed {
        !is_remote_request(peer_addr)
    } else {
        let request_is_remote = is_away_from_home(peer_addr);
        let actor = match request_actor(&state.app, &headers, request_is_remote) {
            Ok(actor) => actor,
            Err(response) => return response,
        };
        if !actor.is_authenticated() && !actor.is_system {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        actor.is_admin() || actor.is_system
    };

    let public = match public_system_info(&state, &headers) {
        Ok(info) => info,
        Err(response) => return response,
    };
    let config = state.app.config();
    let program_data_path = config
        .database_path
        .parent()
        .map(path_to_string)
        .or_else(|| Some(path_to_string(&config.database_path)))
        .filter(|_| show_paths);
    let info = SystemInfoResponse {
        public,
        operating_system_display_name: "",
        package_name: None,
        has_pending_restart: false,
        is_shutting_down: false,
        supports_library_monitor: false,
        web_socket_port_number: config.listen_addr.port(),
        completed_installations: Vec::new(),
        can_self_restart: true,
        can_launch_web_browser: false,
        program_data_path,
        web_path: config
            .web_asset_dir
            .as_deref()
            .map(path_to_string)
            .filter(|_| show_paths),
        items_by_name_path: None,
        cache_path: show_paths.then(|| path_to_string(&config.search_data_dir)),
        log_path: None,
        internal_metadata_path: show_paths.then(|| path_to_string(&config.search_data_dir)),
        transcoding_temp_path: show_paths.then(|| path_to_string(&config.playback_hls_root_dir)),
        cast_receiver_applications: Vec::new(),
        has_update_available: state.app.has_update_available(),
        encoder_location: "System",
        system_architecture: std::env::consts::ARCH,
    };
    (StatusCode::OK, Json(info)).into_response()
}

pub(crate) async fn utc_time_handler() -> Response {
    let request_reception_time = utc_now_string();
    let response = UtcTimeResponse {
        request_reception_time,
        response_transmission_time: utc_now_string(),
    };
    (StatusCode::OK, Json(response)).into_response()
}

pub(crate) async fn endpoint_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = match request_actor(&state.app, &headers, request_is_remote) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if !actor.is_authenticated() && !actor.is_system {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let is_local = !request_is_remote;
    let response = EndpointInfoResponse {
        is_local,
        is_in_network: is_in_local_network(peer_addr),
    };
    (StatusCode::OK, Json(response)).into_response()
}

pub(crate) async fn logs_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if let Err(response) = require_admin(&state, &headers, peer_addr) {
        return response;
    }

    let log_dir = log_directory(&state);
    (StatusCode::OK, Json(log_files(log_dir))).into_response()
}

pub(crate) async fn log_file_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<LogFileQuery>,
) -> Response {
    if let Err(response) = require_admin(&state, &headers, peer_addr) {
        return response;
    }
    let Some(name) = query
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = find_log_file(log_directory(&state), name) else {
        return (StatusCode::NOT_FOUND, "Log file not found.").into_response();
    };
    match std::fs::read(path) {
        Ok(contents) => (
            StatusCode::OK,
            [(CONTENT_TYPE, "text/plain; charset=utf-8")],
            contents,
        )
            .into_response(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(error) => {
            warn!(%error, "failed to read jellyfin-compatible system log file");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn storage_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = match request_actor(&state.app, &headers, request_is_remote) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if !actor.is_authenticated() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !actor.is_admin() && !actor.is_system {
        return StatusCode::FORBIDDEN.into_response();
    }

    let config = state.app.config();
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to resolve library roots for storage info");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let disks = Disks::new_with_refreshed_list();
    let program_data_path = config
        .database_path
        .parent()
        .unwrap_or_else(|| config.database_path.as_path());
    let storage = SystemStorageResponse {
        program_data_folder: folder_storage(&disks, program_data_path),
        web_folder: optional_folder_storage(&disks, config.web_asset_dir.as_deref()),
        image_cache_folder: folder_storage(&disks, &config.search_data_dir),
        cache_folder: folder_storage(&disks, &config.search_data_dir),
        log_folder: folder_storage(&disks, program_data_path),
        internal_metadata_folder: folder_storage(&disks, &config.search_data_dir),
        transcoding_temp_folder: folder_storage(&disks, &config.playback_hls_root_dir),
        libraries: roots
            .into_iter()
            .map(|root| LibraryStorageResponse {
                id: root.id.to_string(),
                name: root.name,
                folders: vec![folder_storage(&disks, Path::new(&root.path))],
            })
            .collect(),
    };
    (StatusCode::OK, Json(storage)).into_response()
}

fn require_admin(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> Result<(), Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(())
}

fn require_local_or_admin(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> Result<(), Response> {
    let request_is_remote = is_remote_request(peer_addr);
    if !request_is_remote {
        return Ok(());
    }
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(())
}

fn log_directory(state: &ApiState) -> &Path {
    let config = state.app.config();
    config
        .database_path
        .parent()
        .unwrap_or_else(|| config.database_path.as_path())
}

fn log_files(log_dir: &Path) -> Vec<LogFileResponse> {
    let Ok(entries) = std::fs::read_dir(log_dir) else {
        return Vec::new();
    };
    let mut files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| log_file_response(entry.path()))
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .date_modified
            .cmp(&left.date_modified)
            .then(right.date_created.cmp(&left.date_created))
            .then(left.name.cmp(&right.name))
    });
    files
}

fn log_file_response(path: PathBuf) -> Option<LogFileResponse> {
    if !is_log_file(&path) {
        return None;
    }
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().to_string();
    Some(LogFileResponse {
        name,
        size: metadata.len(),
        date_created: system_time_string(metadata.created().unwrap_or(SystemTime::UNIX_EPOCH)),
        date_modified: system_time_string(metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH)),
    })
}

fn find_log_file(log_dir: &Path, requested_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(log_dir).ok()?;
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            is_log_file(path)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.eq_ignore_ascii_case(requested_name))
        })
}

fn is_log_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("log") || extension.eq_ignore_ascii_case("txt")
        })
}

fn system_time_string(time: SystemTime) -> String {
    DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn utc_now_string() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn optional_folder_storage(disks: &Disks, path: Option<&Path>) -> FolderStorageResponse {
    path.map(|path| folder_storage(disks, path))
        .unwrap_or_else(|| unknown_folder_storage(""))
}

fn folder_storage(disks: &Disks, path: &Path) -> FolderStorageResponse {
    let path_text = path_to_string(path);
    let Some(disk) = disks
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
    else {
        return unknown_folder_storage(path_text);
    };
    let total_space = disk.total_space();
    let free_space = disk.available_space();
    FolderStorageResponse {
        path: path_text,
        free_space,
        used_space: total_space.saturating_sub(free_space),
        storage_type: Some(format!("{:?}", disk.kind())),
        device_id: Some(disk.name().to_string_lossy().to_string()),
    }
}

fn unknown_folder_storage(path: impl Into<String>) -> FolderStorageResponse {
    FolderStorageResponse {
        path: path.into(),
        free_space: 0,
        used_space: 0,
        storage_type: None,
        device_id: None,
    }
}

/// An address apps can reach. A server that listens on every address cannot
/// name one itself, so it repeats the one the app just used.
fn local_address(listen: SocketAddr, headers: &HeaderMap) -> String {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .filter(|host| host.parse::<axum::http::uri::Authority>().is_ok());
    match host {
        Some(host) if listen.ip().is_unspecified() => format!("http://{host}"),
        _ => format!("http://{listen}"),
    }
}

fn public_system_info(
    state: &ApiState,
    headers: &HeaderMap,
) -> Result<PublicSystemInfoResponse, Response> {
    let installation_id = match state.app.installation_id() {
        Ok(id) => id,
        Err(error) => {
            warn!(%error, "failed to resolve public system installation id");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    let startup_wizard_completed = match state.app.owner_bootstrap_allowed() {
        Ok(allowed) => !allowed,
        Err(error) => {
            warn!(%error, "failed to resolve public system startup state");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    Ok(PublicSystemInfoResponse {
        local_address: local_address(state.app.config().listen_addr, headers),
        server_name: volt_server_core::clients::model::DEFAULT_SERVER_NAME,
        version: volt_server_core::updates::CURRENT_VERSION,
        product_name: SYSTEM_PRODUCT_NAME,
        operating_system: "",
        id: installation_id,
        startup_wizard_completed,
    })
}

fn path_to_string(path: &Path) -> String {
    path.display().to_string()
}

fn is_in_local_network(peer_addr: SocketAddr) -> bool {
    match peer_addr.ip() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => {
            ip.is_loopback() || is_unique_local_ipv6(ip) || is_unicast_link_local_ipv6(ip)
        }
    }
}

fn is_unique_local_ipv6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

fn is_unicast_link_local_ipv6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}
