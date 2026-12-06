use crate::{
    context::{app_context, request_actor},
    schema::ApiState,
};
use async_graphql::{Context, Object, SimpleObject};
use axum::{
    body::Body,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;
#[derive(Default)]
pub struct TrailersMutation;
#[derive(SimpleObject)]
pub struct TrailerPayload {
    state: String,
    message: Option<String>,
    stream_url: Option<String>,
    provider: Option<String>,
}
#[Object]
impl TrailersMutation {
    /// Explicit user action. Metadata is read from Volt; preparation never touches SMG.
    async fn prepare_trailer(
        &self,
        ctx: &Context<'_>,
        item_ref: String,
    ) -> async_graphql::Result<TrailerPayload> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let status = tokio::task::spawn_blocking(move || app.prepare_trailer(&actor, &item_ref))
            .await
            .map_err(|_| async_graphql::Error::new("Trailer request failed"))?
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(TrailerPayload {
            state: status.state,
            message: status.message,
            stream_url: status.stream_url,
            provider: status.provider,
        })
    }
}
pub(crate) async fn stream(
    State(state): State<ApiState>,
    Path(ticket): Path<String>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let app = state.app.clone();
    let path = match tokio::task::spawn_blocking(move || {
        app.trailer_file(&ticket, crate::schema::is_remote_request(peer))
    })
    .await
    {
        Ok(Ok(path)) => path,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let length = match file.metadata().await {
        Ok(m) => m.len(),
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let range = match byte_range(
        headers.get(header::RANGE).and_then(|h| h.to_str().ok()),
        length,
    ) {
        Some(range) => range,
        None => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{length}"))
                .body(Body::empty())
                .unwrap();
        }
    };
    let partial = headers.contains_key(header::RANGE);
    let count = range.1 - range.0 + 1;
    if file.seek(SeekFrom::Start(range.0)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let mut response = Response::builder()
        .status(if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, count.to_string())
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer");
    if partial {
        response = response.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{length}", range.0, range.1),
        )
    }
    response
        .body(if method == Method::HEAD {
            Body::empty()
        } else {
            Body::from_stream(ReaderStream::new(file.take(count)))
        })
        .unwrap()
}
fn byte_range(value: Option<&str>, length: u64) -> Option<(u64, u64)> {
    if length == 0 {
        return None;
    }
    let Some(value) = value else {
        return Some((0, length - 1));
    };
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    if start.is_empty() {
        let suffix = end.parse::<u64>().ok()?;
        return (suffix > 0).then_some((length.saturating_sub(suffix), length - 1));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        length - 1
    } else {
        end.parse::<u64>().ok()?.min(length - 1)
    };
    (start < length && end >= start).then_some((start, end))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_support_ios_seeking() {
        assert_eq!(byte_range(Some("bytes=80-99"), 200), Some((80, 99)));
        assert_eq!(byte_range(Some("bytes=-20"), 200), Some((180, 199)));
        assert_eq!(byte_range(Some("bytes=80-"), 200), Some((80, 199)));
        assert_eq!(byte_range(Some("bytes=200-"), 200), None);
        assert_eq!(byte_range(Some("bytes=0-3,5-8"), 200), None);
    }
}
