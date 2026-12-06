use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use uuid::Uuid;
use volt_model::identity::ids::MediaSourceId;
use volt_model::library::{LibraryItemKind, MediaSourceTechnicalDetails};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

pub(crate) async fn video_attachment_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((video_id, media_source_id, index)): AxumPath<(String, String, String)>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let video_id = match Uuid::parse_str(video_id.as_str()) {
        Ok(video_id) => video_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let media_source_id = match media_source_id.parse::<MediaSourceId>() {
        Ok(media_source_id) => media_source_id,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let index = match index.parse::<i32>() {
        Ok(index) if index >= 0 => index as u32,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    let source = match state.app.playback_media_source(&actor, media_source_id) {
        Ok(Some(source)) => source,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(
                %error,
                %media_source_id,
                "failed to load jellyfin-compatible video attachment source"
            );
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    if !source_belongs_to_video(source.owner_kind, source.owner_id.as_deref(), video_id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !has_attachment_index(source.technical_details.as_ref(), index) {
        return StatusCode::NOT_FOUND.into_response();
    }

    // Volt has metadata for embedded attachments today, but raw attachment byte
    // extraction is not exposed outside managed subtitle-artifact derivation yet.
    StatusCode::NOT_FOUND.into_response()
}

fn source_belongs_to_video(
    owner_kind: Option<LibraryItemKind>,
    owner_id: Option<&str>,
    video_id: Uuid,
) -> bool {
    if !matches!(
        owner_kind,
        Some(LibraryItemKind::Movie | LibraryItemKind::Episode)
    ) {
        return false;
    }
    owner_id
        .and_then(|owner_id| Uuid::parse_str(owner_id).ok())
        .is_some_and(|owner_id| owner_id == video_id)
}

fn has_attachment_index(details: Option<&MediaSourceTechnicalDetails>, index: u32) -> bool {
    details.is_some_and(|details| {
        details
            .attachment_tracks
            .iter()
            .any(|attachment| attachment.stream_index == index)
    })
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
