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
use volt_server_core::app::music::MusicAsset;

#[derive(SimpleObject)]
pub struct Album {
    id: String,
    title: String,
    artist: String,
    artwork_url: Option<String>,
    tracks: Vec<Track>,
}
#[derive(SimpleObject)]
pub struct Track {
    id: String,
    title: String,
    artist: String,
    duration_ms: Option<i64>,
    bitrate_kbps: Option<u32>,
    format: String,
    lyrics: Option<String>,
    stream_url: String,
}

#[derive(SimpleObject)]
pub struct InventoryTrack {
    id: String,
    title: String,
    artist: String,
    album: String,
    format: String,
}

pub async fn inventory(
    ctx: &Context<'_>,
    root: String,
) -> async_graphql::Result<Vec<InventoryTrack>> {
    let app = app_context(ctx).app.clone();
    let actor = request_actor(ctx).clone();
    let root = root.parse()?;
    let albums =
        tokio::task::spawn_blocking(move || app.library_music_inventory(&actor, root)).await??;
    Ok(albums
        .into_iter()
        .flat_map(|album| {
            album.tracks.into_iter().map(move |track| InventoryTrack {
                id: track.id,
                title: track.title,
                artist: track.artist,
                album: album.title.clone(),
                format: track.format,
            })
        })
        .collect())
}
pub async fn albums(ctx: &Context<'_>) -> async_graphql::Result<Vec<Album>> {
    let app = app_context(ctx).app.clone();
    let actor = request_actor(ctx).clone();
    let albums = tokio::task::spawn_blocking(move || app.music_albums(&actor)).await??;
    Ok(albums
        .into_iter()
        .map(|a| Album {
            id: a.id,
            title: a.title,
            artist: a.artist,
            artwork_url: a.artwork_url,
            tracks: a
                .tracks
                .into_iter()
                .map(|t| Track {
                    id: t.id,
                    title: t.title,
                    artist: t.artist,
                    duration_ms: t.duration_ms,
                    bitrate_kbps: t.bitrate_kbps,
                    format: t.format,
                    lyrics: t.lyrics,
                    stream_url: t.stream_url,
                })
                .collect(),
        })
        .collect())
}
pub async fn stream(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((ticket, asset)): Path<(Uuid, String)>,
    req: Request,
) -> Response {
    let app = state.app.clone();
    let Ok(Ok(asset)) = tokio::task::spawn_blocking(move || {
        app.music_asset(ticket, &asset, is_away_from_home(peer))
    })
    .await
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let file = match asset {
        MusicAsset::File(file) => file,
        MusicAsset::Picture { mime, data } => {
            return (
                [
                    ("content-type", mime),
                    ("cache-control", "private, no-store"),
                    ("x-content-type-options", "nosniff"),
                ],
                data,
            )
                .into_response();
        }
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
