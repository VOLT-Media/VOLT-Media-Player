use std::net::SocketAddr;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectoryContentsQuery {
    #[serde(default, alias = "Path")]
    path: Option<String>,
    #[serde(default, alias = "IncludeFiles")]
    include_files: bool,
    #[serde(default, alias = "IncludeDirectories")]
    include_directories: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParentPathQuery {
    #[serde(default, alias = "Path")]
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ValidatePathRequest {
    #[serde(default, alias = "ValidateWritable")]
    validate_writable: bool,
    #[serde(alias = "Path")]
    path: Option<String>,
    #[serde(alias = "IsFile")]
    is_file: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct FileSystemEntryResponse {
    name: String,
    path: String,
    #[serde(rename = "Type")]
    entry_type: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct DefaultDirectoryBrowserResponse {
    path: Option<String>,
}

pub(crate) async fn directory_contents_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<DirectoryContentsQuery>,
) -> Response {
    let _actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(path) = normalized_query_value(query.path.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if is_unc_server_root(path) {
        return (StatusCode::OK, Json(Vec::<FileSystemEntryResponse>::new())).into_response();
    }

    let entries = match directory_entries(
        Path::new(path),
        query.include_files,
        query.include_directories,
    ) {
        Ok(entries) => entries,
        Err(error) => {
            warn!(%error, path, "failed to list jellyfin-compatible directory contents");
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    (StatusCode::OK, Json(entries)).into_response()
}

pub(crate) async fn validate_path_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Option<Json<ValidatePathRequest>>,
) -> Response {
    let _actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(Json(request)) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = request
        .path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = Path::new(path);

    match request.is_file {
        Some(true) if !path.is_file() => return StatusCode::NOT_FOUND.into_response(),
        Some(false) if !path.is_dir() => return StatusCode::NOT_FOUND.into_response(),
        Some(_) => {}
        None if !path.exists() => return StatusCode::NOT_FOUND.into_response(),
        None if request.validate_writable && !path_is_writable(path) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        None => {}
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn drives_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(drive_entries())).into_response()
}

pub(crate) async fn parent_path_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ParentPathQuery>,
) -> Response {
    let _actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(path) = normalized_query_value(query.path.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    (StatusCode::OK, Json(parent_path(path))).into_response()
}

pub(crate) async fn default_directory_browser_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(DefaultDirectoryBrowserResponse { path: None }),
    )
        .into_response()
}

fn directory_entries(
    path: &Path,
    include_files: bool,
    include_directories: bool,
) -> std::io::Result<Vec<FileSystemEntryResponse>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        let is_directory = metadata.is_dir();
        if !((is_directory && include_directories) || (!is_directory && include_files)) {
            continue;
        }
        let entry_path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        entries.push(FileSystemEntryResponse {
            name,
            path: path_to_string(&entry_path),
            entry_type: if is_directory { "Directory" } else { "File" },
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn drive_entries() -> Vec<FileSystemEntryResponse> {
    #[cfg(windows)]
    {
        let mut entries = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", char::from(letter));
            if Path::new(&root).exists() {
                entries.push(FileSystemEntryResponse {
                    name: root.clone(),
                    path: root,
                    entry_type: "Directory",
                });
            }
        }
        entries
    }
    #[cfg(not(windows))]
    {
        vec![FileSystemEntryResponse {
            name: "/".to_string(),
            path: "/".to_string(),
            entry_type: "Directory",
        }]
    }
}

fn parent_path(path: &str) -> Option<String> {
    if let Some(parent) = unc_parent_path(path) {
        return parent;
    }

    let path = Path::new(path);
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(path_to_string)
}

fn unc_parent_path(path: &str) -> Option<Option<String>> {
    if !path.starts_with('\\') {
        return None;
    }
    let index = path.rfind('\\')?;
    let parent = &path[..index];
    if parent.trim_start_matches('\\').trim().is_empty() {
        Some(None)
    } else {
        Some(Some(parent.to_string()))
    }
}

fn path_is_writable(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let probe = path.join(format!(
        ".volt-path-write-test-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    match std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            true
        }
        Err(_) => false,
    }
}

fn is_unc_server_root(path: &str) -> bool {
    path.starts_with("\\\\") && path.rfind('\\') == Some(1)
}

fn path_to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn first_setup_or_admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    match state.app.owner_bootstrap_allowed() {
        // First-run setup is only open to the operator on the server itself.
        Ok(true) if !is_remote_request(peer_addr) => return Ok(state.app.system_actor()),
        Ok(true) => return Err(StatusCode::FORBIDDEN.into_response()),
        Ok(false) => {}
        Err(error) => {
            warn!(%error, "failed to resolve first-time setup state for environment routes");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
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
