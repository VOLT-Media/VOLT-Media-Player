//! `/api/volt/remote`: what the cast button and the phone remote call.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use super::casting::{CastViewer, Refusal, TitleRequest};
use super::command::RemoteCommand;
use super::{Viewer, is_home_network, play_message};
use crate::schema::{ApiState, request_actor, is_away_from_home};

/// Longest text the on-screen keyboard fields take.
const MAX_TEXT_CHARS: usize = 500;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlayRequest {
    playable_ref: String,
    #[serde(default)]
    position_ms: Option<u64>,
    #[serde(default)]
    audio: Option<u32>,
    /// A negative index means no subtitles; left out, the app follows its own setting.
    #[serde(default)]
    subtitle: Option<i64>,
    /// Chromecast only; apps follow their own setting.
    #[serde(default = "yes")]
    autoplay_next: bool,
}

fn yes() -> bool {
    true
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let message = if self.status == StatusCode::INTERNAL_SERVER_ERROR {
            warn!(error = self.message, "remote control request failed");
            "Something went wrong. Try again.".to_string()
        } else {
            self.message
        };
        (self.status, Json(json!({ "error": message }))).into_response()
    }
}

pub(crate) async fn targets_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Response {
    let (_, viewer) = match viewer(&state, &headers, peer) {
        Ok(found) => found,
        Err(response) => return response,
    };
    Json(json!({ "targets": state.remote.targets(viewer) })).into_response()
}

pub(crate) async fn play_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(target): AxumPath<String>,
    Json(request): Json<PlayRequest>,
) -> Response {
    let (actor, viewer) = match viewer(&state, &headers, peer) {
        Ok(found) => found,
        Err(response) => return response,
    };
    if let Err(error) = state.app.ensure_playback_event_access(&actor, false) {
        warn!(%error, "remote playback refused");
        return Refusal::new(StatusCode::FORBIDDEN, "You can't play this title here.")
            .into_response();
    }
    match play(&state, &actor, viewer, &target, request).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

async fn play(
    state: &ApiState,
    actor: &ActorContext,
    viewer: Viewer,
    target: &str,
    request: PlayRequest,
) -> Result<(), Refusal> {
    let Some(device) = cast_device(state, viewer, target) else {
        let session = state
            .remote
            .player_session(viewer.user, target)
            .ok_or_else(gone)?;
        let playable = state
            .app
            .player_playable(actor, request.playable_ref.trim())
            .map_err(|error| {
                warn!(%error, "remote playback refused");
                Refusal::new(StatusCode::FORBIDDEN, "You can't play this title here.")
            })?
            .ok_or_else(|| Refusal::new(StatusCode::NOT_FOUND, "This title isn't available."))?;
        let message = play_message(
            "PlayNow",
            &[playable.item_id],
            request.position_ms,
            Some(&playable.playable_ref),
            request.audio.map(Into::into),
            request.subtitle.map(|index| index.max(-1)),
        );
        return if state.remote.send_to_player(session, &message) {
            Ok(())
        } else {
            Err(gone())
        };
    };
    let (Some(user), Some(session)) = (actor.user.as_ref(), viewer.session) else {
        return Err(Refusal::new(StatusCode::FORBIDDEN, "Sign in to cast."));
    };
    let name = if user.display_name.trim().is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    };
    state
        .remote
        .cast(
            device,
            CastViewer {
                session,
                user: viewer.user,
                name,
            },
            TitleRequest {
                playable_ref: request.playable_ref,
                position_ms: request.position_ms,
                audio: request.audio,
                subtitle: request.subtitle.and_then(|index| u32::try_from(index).ok()),
                autoplay_next: request.autoplay_next,
            },
        )
        .await
}

pub(crate) async fn command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(target): AxumPath<String>,
    Json(command): Json<RemoteCommand>,
) -> Response {
    let (_, viewer) = match viewer(&state, &headers, peer) {
        Ok(found) => found,
        Err(response) => return response,
    };
    if let RemoteCommand::Text { text } = &command
        && text.chars().count() > MAX_TEXT_CHARS
    {
        return Refusal::new(StatusCode::BAD_REQUEST, "That text is too long.").into_response();
    }
    let result = if let Some(device) = cast_device(&state, viewer, &target) {
        state.remote.cast_command(&device, viewer.user, command)
    } else {
        let delivered = state
            .remote
            .player_session(viewer.user, &target)
            .is_some_and(|session| state.remote.send_to_player(session, &command.message()));
        if delivered { Ok(()) } else { Err(gone()) }
    };
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

/// Away from home a Chromecast doesn't exist: its owner can't see what it does.
fn cast_device(
    state: &ApiState,
    viewer: Viewer,
    target: &str,
) -> Option<volt_server_core::casting::CastDevice> {
    viewer
        .at_home
        .then(|| state.remote.cast_device(target))
        .flatten()
}

fn gone() -> Refusal {
    Refusal::new(
        StatusCode::NOT_FOUND,
        "That screen isn't connected any more. Open VOLT on it and try again.",
    )
}

fn viewer(
    state: &ApiState,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<(ActorContext, Viewer), Response> {
    let actor = request_actor(&state.app, headers, is_away_from_home(peer))?;
    let Some(user) = actor.user_id() else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    let viewer = Viewer {
        user,
        session: actor.session_id(),
        at_home: is_home_network(peer.ip()),
    };
    Ok((actor, viewer))
}
