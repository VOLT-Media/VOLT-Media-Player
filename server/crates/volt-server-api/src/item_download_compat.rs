use std::net::SocketAddr;
use std::path::Path;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;
use tracing::warn;
use volt_model::library::MediaSourceSummary;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Clone, Copy)]
pub(crate) enum DownloadDisposition {
    Inline,
    Attachment,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ItemSourceAccess {
    File,
    Playback,
    Download,
}

#[derive(Debug, Clone, Copy)]
struct ByteRange {
    start: u64,
    end: u64,
}

pub(crate) async fn item_file_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    item_download_response(
        state,
        headers,
        peer_addr,
        item_id,
        ItemSourceAccess::File,
        DownloadDisposition::Inline,
    )
    .await
}

pub(crate) async fn item_download_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    item_download_response(
        state,
        headers,
        peer_addr,
        item_id,
        ItemSourceAccess::Download,
        DownloadDisposition::Attachment,
    )
    .await
}

pub(crate) async fn item_download_response(
    state: ApiState,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    item_id: String,
    access: ItemSourceAccess,
    disposition: DownloadDisposition,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let source = match item_media_source(&state, &actor, &item_id, access) {
        Ok(Some(source)) => source,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, %item_id, "failed to resolve jellyfin-compatible item download");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    serve_media_source(&source, &headers, disposition).await
}

fn item_media_source(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    access: ItemSourceAccess,
) -> anyhow::Result<Option<MediaSourceSummary>> {
    match access {
        ItemSourceAccess::File => state.app.file_media_source(actor, item_id),
        ItemSourceAccess::Playback => state.app.playback_stream_media_source(actor, item_id),
        ItemSourceAccess::Download => state.app.download_media_source(actor, item_id),
    }
}

async fn serve_media_source(
    source: &MediaSourceSummary,
    headers: &HeaderMap,
    disposition: DownloadDisposition,
) -> Response {
    let metadata = match tokio::fs::metadata(&source.path).await {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_length = metadata.len();
    let Some(range) = parse_byte_range(headers.get(RANGE), total_length) else {
        return range_not_satisfiable_response(total_length);
    };
    let range = range.unwrap_or(ByteRange {
        start: 0,
        end: total_length.saturating_sub(1),
    });
    let content_length = range.end.saturating_sub(range.start).saturating_add(1);
    let partial = range.start != 0 || range.end.saturating_add(1) != total_length;

    let file = match tokio::fs::File::open(&source.path).await {
        Ok(file) => file,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut file = file;
    if file.seek(SeekFrom::Start(range.start)).await.is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let stream = ReaderStream::new(file.take(content_length));
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };

    let headers = response.headers_mut();
    let content_type = mime_guess::from_path(&source.path)
        .first_or_octet_stream()
        .to_string();
    let _ = insert_header(headers, CONTENT_TYPE, &content_type);
    let _ = insert_header(headers, ACCEPT_RANGES, "bytes");
    let _ = insert_header(headers, CONTENT_LENGTH, &content_length.to_string());
    let _ = insert_header(
        headers,
        CONTENT_DISPOSITION,
        &content_disposition(disposition, &source.path),
    );
    if partial {
        let _ = insert_header(
            headers,
            CONTENT_RANGE,
            &format!("bytes {}-{}/{}", range.start, range.end, total_length),
        );
    }
    response
}

fn parse_byte_range(value: Option<&HeaderValue>, total_length: u64) -> Option<Option<ByteRange>> {
    let Some(value) = value else {
        return Some(None);
    };
    let value = value.to_str().ok()?.trim();
    let value = value.strip_prefix("bytes=")?;
    let (start, end) = value.split_once('-')?;
    if start.is_empty() {
        let suffix = end.parse::<u64>().ok()?;
        if suffix == 0 || total_length == 0 {
            return None;
        }
        let suffix = suffix.min(total_length);
        return Some(Some(ByteRange {
            start: total_length - suffix,
            end: total_length - 1,
        }));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        total_length.checked_sub(1)?
    } else {
        end.parse::<u64>().ok()?
    };
    if total_length == 0 || start > end || end >= total_length {
        return None;
    }
    Some(Some(ByteRange { start, end }))
}

fn range_not_satisfiable_response(total_length: u64) -> Response {
    let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    let _ = insert_header(
        response.headers_mut(),
        CONTENT_RANGE,
        &format!("bytes */{total_length}"),
    );
    response
}

fn content_disposition(disposition: DownloadDisposition, path: &str) -> String {
    let disposition = match disposition {
        DownloadDisposition::Inline => "inline",
        DownloadDisposition::Attachment => "attachment",
    };
    let Some(file_name) = Path::new(path).file_name().and_then(|name| name.to_str()) else {
        return disposition.to_string();
    };
    format!(
        "{disposition}; filename=\"{}\"",
        safe_header_file_name(file_name)
    )
}

fn safe_header_file_name(file_name: &str) -> String {
    file_name
        .chars()
        .filter(|ch| !matches!(ch, '"' | '\\' | '\r' | '\n'))
        .collect()
}

fn insert_header(
    headers: &mut HeaderMap,
    name: axum::http::header::HeaderName,
    value: &str,
) -> std::result::Result<(), ()> {
    let value = HeaderValue::from_str(value).map_err(|_| ())?;
    headers.insert(name, value);
    Ok(())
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
