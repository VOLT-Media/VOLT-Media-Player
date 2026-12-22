//! Jellyfin's backup routes, answered from the same backups as the admin app.

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{SecondsFormat, TimeZone, Utc};
use std::net::SocketAddr;
use std::path::Path;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::backups::model::BackupEntry;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct BackupManifestQuery {
    #[serde(default, alias = "Path")]
    path: Option<String>,
}

/// Jellyfin also offers trickplay and subtitles. VOLT makes those again after a
/// restore, and always includes the database, so only `Metadata` is a choice here.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct BackupOptionsRequest {
    #[serde(alias = "metadata")]
    metadata: bool,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct BackupRestoreRequest {
    #[serde(default, rename = "ArchiveFileName", alias = "archiveFileName")]
    archive_file_name: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct BackupManifestResponse {
    server_version: String,
    backup_engine_version: String,
    date_created: String,
    path: String,
    options: BackupOptionsResponse,
}

#[derive(Debug, serde::Serialize)]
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
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let app = state.app.clone();
    respond(
        move || {
            Ok(app
                .backups(&actor)?
                .iter()
                .rev()
                .filter_map(manifest_response)
                .collect::<Vec<_>>())
        },
        "list backups",
    )
    .await
}

pub(crate) async fn create_backup_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Option<Json<BackupOptionsRequest>>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let include_artwork = body.map(|Json(options)| options.metadata);
    let app = state.app.clone();
    let action = app.http_action_context(is_remote_request(peer_addr));
    respond(
        move || {
            let backup = app.create_backup_with_action(&action, &actor, include_artwork)?;
            Ok(manifest_response(&backup))
        },
        "create a backup",
    )
    .await
}

pub(crate) async fn backup_manifest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<BackupManifestQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(file_name) = requested_file_name(query.path) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let app = state.app.clone();
    match tokio::task::spawn_blocking(move || app.backup(&actor, &file_name)).await {
        Ok(Ok(Some(backup))) => match manifest_response(&backup) {
            Some(manifest) => (StatusCode::OK, Json(manifest)).into_response(),
            // Jellyfin's answer for an archive it cannot read.
            None => StatusCode::NO_CONTENT.into_response(),
        },
        Ok(Ok(None)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => failure(&error, "read a backup"),
        Err(error) => failure(&error.into(), "read a backup"),
    }
}

/// Restores a backup and restarts the server.
///
/// Jellyfin's request has no room for the owner's password, which VOLT asks for before a
/// restore, so a signed-in person is sent to the admin app. An API key, which only the
/// owner can make, is enough on its own.
pub(crate) async fn restore_backup_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Option<Json<BackupRestoreRequest>>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(file_name) = body.and_then(|Json(request)| requested_file_name(request.archive_file_name))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !actor.is_system {
        return (
            StatusCode::FORBIDDEN,
            "Restore this backup from Backups in the VOLT server admin.",
        )
            .into_response();
    }
    let app = state.app.clone();
    let action = app.http_action_context(is_remote_request(peer_addr));
    let restored = tokio::task::spawn_blocking(move || {
        if app.backup(&actor, &file_name)?.is_none() {
            return Ok(false);
        }
        app.restore_backup_with_action(&action, &actor, &file_name, None, None)?;
        Ok(true)
    })
    .await;
    match restored {
        Ok(Ok(true)) => {
            crate::backups::restart_soon(state.app);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Ok(false)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => failure(&error, "restore a backup"),
        Err(error) => failure(&error.into(), "restore a backup"),
    }
}

async fn respond<T: serde::Serialize + Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    purpose: &'static str,
) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(Err(error)) => failure(&error, purpose),
        Err(error) => failure(&error.into(), purpose),
    }
}

fn failure(error: &anyhow::Error, purpose: &str) -> Response {
    let message = format!("{error:#}");
    warn!(error = message, "could not {purpose}");
    (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
}

fn manifest_response(backup: &BackupEntry) -> Option<BackupManifestResponse> {
    let manifest = backup.manifest.as_ref()?;
    Some(BackupManifestResponse {
        server_version: manifest.server_version.clone(),
        backup_engine_version: "1.0.0".to_string(),
        date_created: Utc
            .timestamp_millis_opt(manifest.created_at_ms as i64)
            .single()?
            .to_rfc3339_opts(SecondsFormat::Millis, true),
        path: backup.path.to_string_lossy().into_owned(),
        options: BackupOptionsResponse {
            metadata: manifest.includes_artwork,
            trickplay: false,
            subtitles: false,
            database: true,
        },
    })
}

/// Jellyfin clients send back the full path from the list. Only its last part is used,
/// so a request can never reach outside the backup folder.
fn requested_file_name(value: Option<String>) -> Option<String> {
    Path::new(value?.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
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
