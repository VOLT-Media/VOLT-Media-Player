use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

pub(crate) async fn item_lyrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if invalid_uuid(&item_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match item_lyrics(&state.app, &actor, &item_id) {
        Ok(Some(lyrics)) => Json(lyrics).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::warn!(error = %error, item_id = %item_id, "failed to load item lyrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct UploadLyricsQuery {
    #[serde(rename = "fileName")]
    file_name: String,
}

pub(crate) async fn upload_item_lyrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<UploadLyricsQuery>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if invalid_uuid(&item_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(extension) = lyric_extension(&query.file_name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match save_item_lyrics(&state.app, &actor, &item_id, extension, &body) {
        Ok(Some(lyrics)) => Json(lyrics).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::warn!(error = %error, item_id = %item_id, "failed to save item lyrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn delete_item_lyrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if invalid_uuid(&item_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match delete_item_lyrics(&state.app, &actor, &item_id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::warn!(error = %error, item_id = %item_id, "failed to delete item lyrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn remote_lyrics_search_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if invalid_uuid(&item_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state.app.lyric_media_sources(&actor, &item_id) {
        Ok(sources) if sources.is_empty() => StatusCode::NOT_FOUND.into_response(),
        Ok(_) => Json(Vec::<RemoteLyricInfoDto>::new()).into_response(),
        Err(error) => {
            tracing::warn!(error = %error, item_id = %item_id, "failed to search remote lyrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn download_remote_lyrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((item_id, _lyric_id)): AxumPath<(String, String)>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if invalid_uuid(&item_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn remote_lyrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_lyric_id): AxumPath<String>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    StatusCode::NOT_FOUND.into_response()
}

fn invalid_uuid(value: &str) -> bool {
    Uuid::parse_str(value.trim()).is_err()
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

fn item_lyrics(app: &App, actor: &ActorContext, item_id: &str) -> anyhow::Result<Option<LyricDto>> {
    let sources = app.lyric_media_sources(actor, item_id)?;
    for source in sources {
        let Some(path) = find_lyrics_sidecar(Path::new(&source.path)) else {
            continue;
        };
        let Some(lyrics) = parse_lyrics_file(&path)? else {
            continue;
        };
        return Ok(Some(lyrics));
    }
    Ok(None)
}

/// Lyrics for a song: a file beside it, or the words stored inside it.
pub(crate) fn track_lyrics(path: &Path, embedded: Option<&str>) -> Option<serde_json::Value> {
    let lyrics = find_lyrics_sidecar(path)
        .and_then(|sidecar| parse_lyrics_file(&sidecar).ok().flatten())
        .or_else(|| parse_lyrics("lrc", embedded?.as_bytes()))?;
    serde_json::to_value(lyrics).ok()
}

fn save_item_lyrics(
    app: &App,
    actor: &ActorContext,
    item_id: &str,
    extension: &str,
    body: &[u8],
) -> anyhow::Result<Option<LyricDto>> {
    let Some(source) = app.lyric_media_sources_for_write(actor, item_id)?.into_iter().next() else {
        return Ok(None);
    };
    let sidecar_path = lyric_sidecar_path(Path::new(&source.path), extension);
    volt_server_core::safe_fs::replace_file_no_follow(&sidecar_path, body)?;
    parse_lyrics_file(&sidecar_path).map(|lyrics| lyrics.or(Some(txt_lyrics(body))))
}

fn delete_item_lyrics(app: &App, actor: &ActorContext, item_id: &str) -> anyhow::Result<bool> {
    let sources = app.lyric_media_sources_for_write(actor, item_id)?;
    if sources.is_empty() {
        return Ok(false);
    }
    for source in sources {
        let media_path = Path::new(&source.path);
        for extension in SUPPORTED_LYRIC_EXTENSIONS {
            let sidecar_path = lyric_sidecar_path(media_path, extension);
            match std::fs::remove_file(&sidecar_path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(true)
}

const SUPPORTED_LYRIC_EXTENSIONS: [&str; 3] = ["lrc", "elrc", "txt"];

fn lyric_extension(file_name: &str) -> Option<&'static str> {
    let extension = Path::new(file_name.trim())
        .extension()
        .and_then(|value| value.to_str())?;
    SUPPORTED_LYRIC_EXTENSIONS
        .into_iter()
        .find(|supported| extension.eq_ignore_ascii_case(supported))
}

fn find_lyrics_sidecar(media_path: &Path) -> Option<PathBuf> {
    SUPPORTED_LYRIC_EXTENSIONS
        .into_iter()
        .map(|extension| lyric_sidecar_path(media_path, extension))
        .find(|path| path.is_file())
}

fn lyric_sidecar_path(media_path: &Path, extension: &str) -> PathBuf {
    media_path.with_extension(extension)
}

fn parse_lyrics_file(path: &Path) -> anyhow::Result<Option<LyricDto>> {
    let bytes = std::fs::read(path)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    Ok(parse_lyrics(extension, &bytes))
}

fn parse_lyrics(extension: &str, bytes: &[u8]) -> Option<LyricDto> {
    match extension.to_ascii_lowercase().as_str() {
        "lrc" | "elrc" => parse_lrc(bytes).or_else(|| Some(txt_lyrics(bytes))),
        "txt" => Some(txt_lyrics(bytes)),
        _ => None,
    }
}

fn parse_lrc(bytes: &[u8]) -> Option<LyricDto> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        let (timestamps, lyric_text) = lrc_timestamps_and_text(raw_line);
        if timestamps.is_empty() || lyric_text.trim().is_empty() {
            continue;
        }
        for start in timestamps {
            lines.push(LyricLineDto {
                text: lyric_text.trim().to_string(),
                start: Some(start),
                cues: Some(Vec::new()),
            });
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|line| line.start);
    Some(LyricDto {
        metadata: LyricMetadataDto::default(),
        lyrics: lines,
    })
}

fn lrc_timestamps_and_text(line: &str) -> (Vec<i64>, &str) {
    let mut timestamps = Vec::new();
    let mut remainder = line.trim_start();
    while let Some(stripped) = remainder.strip_prefix('[') {
        let Some((tag, after_tag)) = stripped.split_once(']') else {
            break;
        };
        let Some(timestamp) = parse_lrc_timestamp(tag) else {
            remainder = after_tag;
            continue;
        };
        timestamps.push(timestamp);
        remainder = after_tag;
    }
    (timestamps, remainder)
}

fn parse_lrc_timestamp(tag: &str) -> Option<i64> {
    let mut parts = tag.split(':');
    let minutes = parts.next()?.parse::<i64>().ok()?;
    let seconds_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let (seconds, fraction) = seconds_part
        .split_once('.')
        .map_or((seconds_part, ""), |(seconds, fraction)| {
            (seconds, fraction)
        });
    let seconds = seconds.parse::<i64>().ok()?;
    if seconds >= 60 {
        return None;
    }
    let fraction_ms = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 100,
        2 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.get(..3)?.parse::<i64>().ok()?,
    };
    Some(((minutes * 60 + seconds) * 1_000 + fraction_ms) * 10_000)
}

fn txt_lyrics(bytes: &[u8]) -> LyricDto {
    let text = String::from_utf8_lossy(bytes);
    LyricDto {
        metadata: LyricMetadataDto::default(),
        lyrics: text
            .lines()
            .map(|line| LyricLineDto {
                text: line.trim().to_string(),
                start: None,
                cues: None,
            })
            .collect(),
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LyricMetadataDto {}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LyricDto {
    metadata: LyricMetadataDto,
    lyrics: Vec<LyricLineDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LyricLineDto {
    text: String,
    start: Option<i64>,
    cues: Option<Vec<LyricLineCueDto>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LyricLineCueDto {
    position: u32,
    end_position: u32,
    start: i64,
    end: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct RemoteLyricInfoDto {
    id: String,
    provider_name: String,
    lyrics: LyricDto,
}
