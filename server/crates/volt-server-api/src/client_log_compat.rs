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

use crate::schema::{ApiState, is_remote_request, request_actor};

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

fn client_log_file_name(actor: &ActorContext) -> String {
    let principal = actor
        .user_id()
        .map(|id| id.to_string())
        .unwrap_or_else(|| "system".to_string());
    format!("client-log-{principal}-{}.txt", Uuid::now_v7().simple())
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
