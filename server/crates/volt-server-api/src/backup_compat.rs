use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{SecondsFormat, Utc};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct BackupManifestQuery {
    #[serde(default, alias = "Path")]
    path: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct BackupOptionsRequest {
    #[serde(alias = "metadata")]
    metadata: bool,
    #[serde(alias = "trickplay")]
    trickplay: bool,
    #[serde(alias = "subtitles")]
    subtitles: bool,
    #[serde(alias = "database")]
    database: bool,
}

impl Default for BackupOptionsRequest {
    fn default() -> Self {
        Self {
            metadata: false,
            trickplay: false,
            subtitles: false,
            database: true,
        }
    }
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct BackupRestoreRequest {
    #[serde(default, rename = "ArchiveFileName", alias = "archiveFileName")]
    archive_file_name: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct BackupManifestResponse {
    server_version: String,
    backup_engine_version: String,
    date_created: String,
    path: String,
    options: BackupOptionsResponse,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct BackupOptionsResponse {
    metadata: bool,
    trickplay: bool,
    subtitles: bool,
    database: bool,
}

pub(crate) async fn backups_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if let Err(response) = elevated_actor(&state, &headers, peer_addr) {
        return response;
    }

    match backup_manifests(&state) {
        Ok(backups) => (StatusCode::OK, Json(backups)).into_response(),
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible backups");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn create_backup_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Option<Json<BackupOptionsRequest>>,
) -> Response {
    if let Err(response) = elevated_actor(&state, &headers, peer_addr) {
        return response;
    }

    let options = body.map(|Json(options)| options).unwrap_or_default();
    match create_backup_manifest(&state, options) {
        Ok(manifest) => (StatusCode::OK, Json(manifest)).into_response(),
        Err(error) => {
            warn!(%error, "failed to create jellyfin-compatible backup manifest");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn backup_manifest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<BackupManifestQuery>,
) -> Response {
    if let Err(response) = elevated_actor(&state, &headers, peer_addr) {
        return response;
    }
    let Some(path) = query
        .path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    match backup_manifest_for_path(&state, path) {
        Ok(Some(manifest)) => (StatusCode::OK, Json(manifest)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, path, "failed to read jellyfin-compatible backup manifest");
            StatusCode::NO_CONTENT.into_response()
        }
    }
}

pub(crate) async fn restore_backup_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Option<Json<BackupRestoreRequest>>,
) -> Response {
    if let Err(response) = elevated_actor(&state, &headers, peer_addr) {
        return response;
    }

    let Some(Json(request)) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(archive_file_name) = normalized_owned(request.archive_file_name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match sanitized_backup_path(&state, &archive_file_name) {
        Some(path) if path.exists() => StatusCode::NO_CONTENT.into_response(),
        Some(_) => StatusCode::NOT_FOUND.into_response(),
        None => StatusCode::BAD_REQUEST.into_response(),
    }
}

fn create_backup_manifest(
    state: &ApiState,
    options: BackupOptionsRequest,
) -> Result<BackupManifestResponse> {
    let backup_dir = backup_dir(state);
    fs::create_dir_all(&backup_dir)
        .with_context(|| format!("create backup directory {}", backup_dir.display()))?;
    let now = Utc::now();
    let file_name = format!("volt-backup-{}.json", now.timestamp_millis());
    let path = backup_dir.join(file_name);
    let manifest = backup_manifest_response(
        options,
        path.to_string_lossy().into_owned(),
        now.to_rfc3339_opts(SecondsFormat::Millis, true),
    );
    let manifest_json =
        serde_json::to_vec_pretty(&manifest).context("serialize backup manifest")?;
    fs::write(&path, manifest_json)
        .with_context(|| format!("write backup manifest {}", path.display()))?;
    Ok(manifest)
}

fn backup_manifests(state: &ApiState) -> Result<Vec<BackupManifestResponse>> {
    let backup_dir = backup_dir(state);
    if !backup_dir.exists() {
        return Ok(Vec::new());
    }

    let mut manifests = fs::read_dir(&backup_dir)
        .with_context(|| format!("read backup directory {}", backup_dir.display()))?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                return None;
            }
            backup_manifest_from_file(&path).ok()
        })
        .collect::<Vec<_>>();
    manifests.sort_by(|left, right| left.date_created.cmp(&right.date_created));
    Ok(manifests)
}

fn backup_manifest_for_path(
    state: &ApiState,
    path: &str,
) -> Result<Option<BackupManifestResponse>> {
    let Some(path) = sanitized_backup_path(state, path) else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }
    backup_manifest_from_file(&path).map(Some)
}

fn backup_manifest_from_file(path: &Path) -> Result<BackupManifestResponse> {
    let contents =
        fs::read(path).with_context(|| format!("read backup manifest {}", path.display()))?;
    serde_json::from_slice(&contents)
        .with_context(|| format!("parse backup manifest {}", path.display()))
}

fn backup_manifest_response(
    options: BackupOptionsRequest,
    path: String,
    date_created: String,
) -> BackupManifestResponse {
    BackupManifestResponse {
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        backup_engine_version: "1.0.0".to_string(),
        date_created,
        path,
        options: BackupOptionsResponse {
            metadata: options.metadata,
            trickplay: options.trickplay,
            subtitles: options.subtitles,
            database: options.database,
        },
    }
}

fn sanitized_backup_path(state: &ApiState, path: &str) -> Option<PathBuf> {
    let file_name = Path::new(path)
        .file_name()
        .filter(|file_name| !file_name.is_empty())?;
    Some(backup_dir(state).join(file_name))
}

fn backup_dir(state: &ApiState) -> PathBuf {
    let config = state.app.config();
    config
        .database_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| config.database_path.as_path())
        .join("backups")
}

fn normalized_owned(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = request_actor(&state.app, headers, is_remote_request(peer_addr))?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
