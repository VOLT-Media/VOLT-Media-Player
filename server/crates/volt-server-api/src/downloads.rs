//! Downloading titles to a phone or tablet, and bringing its viewing progress back.

use async_graphql::{Context, Enum, InputObject, Object, SimpleObject};
use axum::{
    Json,
    body::Body,
    extract::{ConnectInfo, Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use tower_http::services::ServeFile;
use volt_model::playback::model::PlaybackProfile;
use volt_server_core::app::downloads::{
    DownloadFile, DownloadOption, DownloadOptions, OfflineProgress, StartedDownload,
    StartedDownloads, SyncedProgress,
};
use volt_server_core::playback::service::OfflineQuality;

use crate::context::{app_context, request_action, request_actor};
use crate::long::Long;
use crate::playback::types::PlaybackProfileInputType;
use crate::schema::{ApiState, is_away_from_home};

/// How long a phone waits before it asks again whether a video is ready.
const PREPARING_RETRY_SECS: &str = "15";

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "DownloadQuality")]
pub enum DownloadQualityType {
    Original,
    High,
    Medium,
    Low,
}

impl From<DownloadQualityType> for OfflineQuality {
    fn from(value: DownloadQualityType) -> Self {
        match value {
            DownloadQualityType::Original => Self::Original,
            DownloadQualityType::High => Self::High,
            DownloadQualityType::Medium => Self::Medium,
            DownloadQualityType::Low => Self::Low,
        }
    }
}

impl From<OfflineQuality> for DownloadQualityType {
    fn from(value: OfflineQuality) -> Self {
        match value {
            OfflineQuality::Original => Self::Original,
            OfflineQuality::High => Self::High,
            OfflineQuality::Medium => Self::Medium,
            OfflineQuality::Low => Self::Low,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "DownloadOption")]
pub struct DownloadOptionType {
    quality: DownloadQualityType,
    /// Size of all the titles together. A guess, except for the original file.
    estimated_bytes: Long,
    needs_preparing: bool,
}

#[derive(SimpleObject)]
#[graphql(name = "DownloadOptions")]
pub struct DownloadOptionsType {
    options: Vec<DownloadOptionType>,
    /// How many of the requested titles can be downloaded.
    available: u32,
    /// Why some or all of them can't be.
    message: Option<String>,
}

impl From<DownloadOptions> for DownloadOptionsType {
    fn from(value: DownloadOptions) -> Self {
        Self {
            options: value
                .options
                .into_iter()
                .map(|option: DownloadOption| DownloadOptionType {
                    quality: option.quality.into(),
                    estimated_bytes: Long(option.estimated_bytes),
                    needs_preparing: option.needs_preparing,
                })
                .collect(),
            available: u32::try_from(value.available).unwrap_or(u32::MAX),
            message: value.message,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "StartedDownload")]
pub struct StartedDownloadType {
    id: String,
    /// Where the app fetches the file, relative to the server.
    url: String,
    item_ref: String,
    title: String,
    series_ref: Option<String>,
    series_title: Option<String>,
    season_number: Option<u32>,
    episode_number: Option<u32>,
    duration_ms: Option<u64>,
    container: String,
    estimated_bytes: Long,
    needs_preparing: bool,
    position_ms: u64,
    played: bool,
}

impl From<StartedDownload> for StartedDownloadType {
    fn from(value: StartedDownload) -> Self {
        Self {
            url: format!("/media/downloads/{}/file", value.id),
            id: value.id,
            item_ref: value.item_ref,
            title: value.title,
            series_ref: value.series_ref,
            series_title: value.series_title,
            season_number: value.season_number,
            episode_number: value.episode_number,
            duration_ms: value.duration_ms,
            container: value.container,
            estimated_bytes: Long(value.estimated_bytes),
            needs_preparing: value.needs_preparing,
            position_ms: value.position_ms,
            played: value.played,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "StartedDownloads")]
pub struct StartedDownloadsType {
    downloads: Vec<StartedDownloadType>,
    /// Why some of the requested titles were left out.
    message: Option<String>,
}

impl From<StartedDownloads> for StartedDownloadsType {
    fn from(value: StartedDownloads) -> Self {
        Self {
            downloads: value.downloads.into_iter().map(Into::into).collect(),
            message: value.message,
        }
    }
}

#[derive(InputObject)]
#[graphql(name = "OfflineProgressInput")]
pub struct OfflineProgressInputType {
    item_ref: String,
    position_ms: Option<u64>,
    duration_ms: Option<u64>,
    /// By the device's own clock. Leave out when it was not played on the device.
    watched_at_ms: Option<Long>,
}

#[derive(SimpleObject)]
#[graphql(name = "SyncedProgress")]
pub struct SyncedProgressType {
    item_ref: String,
    position_ms: u64,
    played: bool,
    updated_at_ms: Long,
    /// `false` when the device must delete the title, because access was taken away.
    allowed: bool,
}

impl From<SyncedProgress> for SyncedProgressType {
    fn from(value: SyncedProgress) -> Self {
        Self {
            item_ref: value.item_ref,
            position_ms: value.position_ms,
            played: value.played,
            updated_at_ms: Long(value.updated_at_ms),
            allowed: value.allowed,
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> async_graphql::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| async_graphql::Error::new("The request failed."))?
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

#[derive(Default)]
pub struct DownloadsQuery;

#[Object]
impl DownloadsQuery {
    /// The qualities a device can choose for a film or for a group of episodes.
    async fn download_options(
        &self,
        ctx: &Context<'_>,
        item_refs: Vec<String>,
        profile: PlaybackProfileInputType,
    ) -> async_graphql::Result<DownloadOptionsType> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let profile = PlaybackProfile::from(profile);
        blocking(move || app.download_options(&actor, &item_refs, &profile))
            .await
            .map(Into::into)
    }
}

#[derive(Default)]
pub struct DownloadsMutation;

#[Object]
impl DownloadsMutation {
    async fn start_downloads(
        &self,
        ctx: &Context<'_>,
        item_refs: Vec<String>,
        quality: DownloadQualityType,
        profile: PlaybackProfileInputType,
    ) -> async_graphql::Result<StartedDownloadsType> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let profile = PlaybackProfile::from(profile);
        blocking(move || app.start_downloads(&actor, &item_refs, quality.into(), &profile))
            .await
            .map(Into::into)
    }

    /// Sends what was watched without the server and returns where each title now stands.
    async fn sync_downloads(
        &self,
        ctx: &Context<'_>,
        device_now_ms: Long,
        entries: Vec<OfflineProgressInputType>,
    ) -> async_graphql::Result<Vec<SyncedProgressType>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        let entries = entries
            .into_iter()
            .map(|entry| OfflineProgress {
                item_ref: entry.item_ref,
                position_ms: entry.position_ms,
                duration_ms: entry.duration_ms,
                watched_at_ms: entry.watched_at_ms.map(|value| value.0),
            })
            .collect::<Vec<_>>();
        blocking(move || app.sync_offline_progress(&action, &actor, device_now_ms.0, &entries))
            .await
            .map(|synced| synced.into_iter().map(Into::into).collect())
    }
}

async fn find_file(
    state: &ApiState,
    id: String,
    peer: std::net::SocketAddr,
) -> Result<DownloadFile, StatusCode> {
    let app = state.app.clone();
    tokio::task::spawn_blocking(move || app.download_file(&id, is_away_from_home(peer)))
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result)
        .map_err(|error| {
            tracing::warn!(%error, "a download could not be opened");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// The answer when there is no file to send. Apps read `state`; the status code tells a
/// background downloader whether to try again.
fn state_response(status: StatusCode, file: &DownloadFile) -> Response {
    let (state, percent, message) = match file {
        DownloadFile::Ready { .. } => ("READY", None, None),
        DownloadFile::Preparing { percent } => ("PREPARING", *percent, None),
        DownloadFile::Failed(message) => ("FAILED", None, Some(message.as_str())),
        DownloadFile::Denied => ("DENIED", None, None),
        DownloadFile::Gone => ("GONE", None, None),
    };
    let mut response = (
        status,
        Json(json!({ "state": state, "percent": percent, "message": message })),
    )
        .into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if status == StatusCode::SERVICE_UNAVAILABLE {
        headers.insert(
            header::RETRY_AFTER,
            HeaderValue::from_static(PREPARING_RETRY_SECS),
        );
    }
    response
}

/// Asking also puts the video in the queue, so an app can have the next one prepared early.
pub(crate) async fn status_handler(
    State(state): State<ApiState>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
) -> Response {
    match find_file(&state, id, peer).await {
        Ok(file) => state_response(StatusCode::OK, &file),
        Err(status) => status.into_response(),
    }
}

pub(crate) async fn release_handler(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> StatusCode {
    let app = state.app.clone();
    match tokio::task::spawn_blocking(move || app.release_download(&id)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT,
        Ok(Err(error)) => {
            tracing::warn!(%error, "a download could not be released");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(crate) async fn file_handler(
    State(state): State<ApiState>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    mut request: Request,
) -> Response {
    let file = match find_file(&state, id, peer).await {
        Ok(file) => file,
        Err(status) => return status.into_response(),
    };
    let (path, revision) = match &file {
        DownloadFile::Ready { path, revision } => (path, revision),
        DownloadFile::Preparing { .. } => {
            return state_response(StatusCode::SERVICE_UNAVAILABLE, &file);
        }
        DownloadFile::Failed(_) => return state_response(StatusCode::UNPROCESSABLE_ENTITY, &file),
        DownloadFile::Denied => return state_response(StatusCode::FORBIDDEN, &file),
        DownloadFile::Gone => return state_response(StatusCode::NOT_FOUND, &file),
    };
    let Ok(etag) = HeaderValue::from_str(&format!("\"{revision}\"")) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let headers = request.headers_mut();
    // A resumed download of a file that has changed starts over instead of mixing the two.
    if headers
        .get(header::IF_RANGE)
        .is_some_and(|expected| expected != etag)
    {
        headers.remove(header::RANGE);
    }
    headers.remove(header::IF_MODIFIED_SINCE);
    headers.remove(header::IF_UNMODIFIED_SINCE);
    let mut response = match ServeFile::new(path).try_call(request).await {
        Ok(response) => response.map(Body::new),
        Err(error) => {
            tracing::warn!(%error, "a download could not be read");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    if response.status().is_success() {
        response.headers_mut().insert(header::ETAG, etag);
    }
    // Accounts have different access, so no shared cache may keep this.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}
