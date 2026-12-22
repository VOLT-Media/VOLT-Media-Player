use crate::context::{app_context, request_actor};
use crate::schema::{ApiState, is_away_from_home};
use async_graphql::{Context, SimpleObject};
use axum::{
    extract::{ConnectInfo, Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use std::net::SocketAddr;
use tower_http::services::ServeFile;
use uuid::Uuid;

/// A ROM from a Games library, playable in the player's bundled emulator.
#[derive(SimpleObject)]
pub struct Game {
    id: String,
    title: String,
    file_name: String,
    /// The emulator's system id, such as `nes`, `gba` or `psx`.
    system: String,
    system_name: String,
    size_bytes: u64,
    artwork_url: Option<String>,
    rom_url: String,
    bios_url: Option<String>,
}

pub async fn games(ctx: &Context<'_>) -> async_graphql::Result<Vec<Game>> {
    let app = app_context(ctx).app.clone();
    let actor = request_actor(ctx).clone();
    let games = tokio::task::spawn_blocking(move || app.games(&actor)).await??;
    Ok(games
        .into_iter()
        .map(|g| Game {
            id: g.id,
            title: g.title,
            file_name: g.file_name,
            system: g.system.id.to_owned(),
            system_name: g.system.name.to_owned(),
            size_bytes: g.size_bytes,
            artwork_url: g.artwork_url,
            rom_url: g.rom_url,
            bios_url: g.bios_url,
        })
        .collect())
}

pub async fn file(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((ticket, asset)): Path<(Uuid, String)>,
    req: Request,
) -> Response {
    let app = state.app.clone();
    let Ok(Ok(file)) = tokio::task::spawn_blocking(move || {
        app.game_asset(ticket, &asset, is_away_from_home(peer))
    })
    .await
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match ServeFile::new(file).try_call(req).await {
        Ok(response) => {
            let mut res = response.into_response();
            res.headers_mut()
                .insert("cache-control", "private, no-store".parse().unwrap());
            res.headers_mut()
                .insert("x-content-type-options", "nosniff".parse().unwrap());
            res
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
