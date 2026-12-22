use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use volt_server_core::metadata::artwork_cache::ArtworkVariant;

use crate::schema::{ApiState, is_remote_request, request_actor};

/// The largest picture an admin can upload.
pub(crate) const MAX_ARTWORK_UPLOAD_BYTES: usize = 20 * 1024 * 1024;

/// A person's photo, downloaded from the metadata source once and then kept.
pub(crate) async fn person_photo(
    State(state): State<ApiState>,
    Path(person_id): Path<String>,
) -> Response {
    // A cast list asks for many photos at once; a few at a time is polite to the source.
    static DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let Ok(permit) = DOWNLOADS.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let photo = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        state.app.person_photo(&person_id)
    })
    .await;
    match photo {
        Ok(Ok(Some(photo))) => (
            [
                (CONTENT_TYPE, photo.content_type),
                (CACHE_CONTROL, "private, max-age=86400"),
            ],
            photo.bytes,
        )
            .into_response(),
        Ok(Err(error)) => {
            tracing::debug!(%error, "person photo not available");
            StatusCode::NOT_FOUND.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Uses an uploaded picture for a title. The body is the picture itself.
pub(crate) async fn upload_title_artwork(
    State(state): State<ApiState>,
    Path((item_id, slot)): Path<(String, String)>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    image: Bytes,
) -> Response {
    let variant = match slot.as_str() {
        "poster" => ArtworkVariant::Poster,
        "background" => ArtworkVariant::Background,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let remote = is_remote_request(peer);
    let actor = match request_actor(&state.app, &headers, remote) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let saved = tokio::task::spawn_blocking(move || {
        let action = state.app.http_action_context(remote);
        state
            .app
            .upload_title_artwork(&action, &actor, &item_id, variant, image.to_vec())
    })
    .await;
    match saved {
        Ok(Ok(title)) => Json(json!({ "posterUrl": title.poster_url })).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": error.to_string() })),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
