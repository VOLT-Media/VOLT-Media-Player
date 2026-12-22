use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::header::CONTENT_LENGTH;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tracing::warn;
use uuid::Uuid;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

const MAX_DOCUMENT_SIZE: usize = 1_000_000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ClientLogDocumentResponse {
    file_name: String,
}

pub(crate) async fn document_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if request_is_too_large(&headers) || body.len() > MAX_DOCUMENT_SIZE {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("Payload must be less than {MAX_DOCUMENT_SIZE} bytes"),
        )
            .into_response();
    }

    let file_name = client_log_file_name(&actor);
    let data_dir = state
        .app
        .config()
        .database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("client-logs");
    if let Err(error) = tokio::fs::create_dir_all(&data_dir).await {
        warn!(%error, path = %data_dir.display(), "failed to create client log directory");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let account_prefix = client_log_account_prefix(&actor);
    let prune_dir = data_dir.clone();
    let incoming = body.len() as u64;
    if let Err(error) = tokio::task::spawn_blocking(move || {
        prune_client_logs(&prune_dir, &account_prefix, incoming)
    })
    .await
    .unwrap_or_else(|error| Err(std::io::Error::other(error)))
    {
        warn!(%error, path = %data_dir.display(), "failed to prune client logs");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let file_path = data_dir.join(&file_name);
    if let Err(error) = tokio::fs::write(&file_path, &body).await {
        warn!(%error, path = %file_path.display(), "failed to write jellyfin-compatible client log");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    (
        StatusCode::OK,
        Json(ClientLogDocumentResponse { file_name }),
    )
        .into_response()
}

fn request_is_too_large(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .is_some_and(|value| value > MAX_DOCUMENT_SIZE)
}

/// Client logs kept per account, and in total, before the oldest are removed.
const MAX_LOGS_PER_ACCOUNT: usize = 20;
const MAX_TOTAL_LOG_BYTES: u64 = 100 * 1024 * 1024;

fn client_log_account_prefix(actor: &ActorContext) -> String {
    let principal = actor
        .user_id()
        .map(|id| id.to_string())
        .unwrap_or_else(|| "system".to_string());
    format!("client-log-{principal}-")
}

fn client_log_file_name(actor: &ActorContext) -> String {
    format!("{}{}.txt", client_log_account_prefix(actor), Uuid::now_v7().simple())
}

/// Makes room for one more upload of `incoming` bytes: keeps each account to its
/// most recent logs and the folder under its total size, removing the oldest first.
fn prune_client_logs(dir: &std::path::Path, account_prefix: &str, incoming: u64) -> std::io::Result<()> {
    let mut logs = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("client-log-") {
            continue;
        }
        let modified = metadata.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        logs.push((modified, name, metadata.len()));
    }
    logs.sort();
    let mut removed = vec![false; logs.len()];
    let account_logs = logs
        .iter()
        .enumerate()
        .filter(|(_, (_, name, _))| name.starts_with(account_prefix))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let excess = (account_logs.len() + 1).saturating_sub(MAX_LOGS_PER_ACCOUNT);
    for &index in account_logs.iter().take(excess) {
        removed[index] = true;
    }
    let mut total = logs
        .iter()
        .zip(&removed)
        .filter(|(_, removed)| !**removed)
        .map(|((_, _, len), _)| *len)
        .sum::<u64>()
        + incoming;
    for (index, (_, _, len)) in logs.iter().enumerate() {
        if total <= MAX_TOTAL_LOG_BYTES {
            break;
        }
        if !removed[index] {
            removed[index] = true;
            total = total.saturating_sub(*len);
        }
    }
    for ((_, name, _), removed) in logs.iter().zip(removed) {
        if removed {
            match std::fs::remove_file(dir.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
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
