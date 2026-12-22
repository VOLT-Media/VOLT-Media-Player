//! Server backups for the admin app. Work with small answers goes through GraphQL;
//! the backup files themselves are streamed over plain HTTP.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use async_graphql::{Context, Enum, InputObject, Object, SimpleObject};
use axum::Json;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio_stream::StreamExt;
use tower_http::services::ServeFile;
use tracing::warn;
use volt_server_core::App;
use volt_server_core::backups::model as core;

use crate::context::{RequestClient, app_context, request_action, request_actor};
use crate::jobs::types::JobWeekdayType;
use crate::long::Long;
use crate::schema::{ApiState, is_remote_request};

/// Long enough for the answer to reach the browser before the server restarts.
const RESTART_DELAY: Duration = Duration::from_millis(750);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum BackupTrigger {
    Manual,
    Scheduled,
    BeforeRestore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum BackupFrequency {
    Off,
    Daily,
    Weekly,
}

#[derive(Debug, SimpleObject)]
pub struct Backup {
    file_name: String,
    size_bytes: Long,
    created_at_ms: Long,
    uploaded: bool,
    /// Missing when the file is damaged or is not a VOLT backup.
    details: Option<BackupDetails>,
}

#[derive(Debug, SimpleObject)]
pub struct BackupDetails {
    server_name: String,
    server_version: String,
    trigger: BackupTrigger,
    includes_artwork: bool,
    users: u64,
    libraries: u64,
    titles: u64,
}

impl From<core::BackupEntry> for Backup {
    fn from(value: core::BackupEntry) -> Self {
        Self {
            size_bytes: Long(value.size_bytes),
            created_at_ms: Long(value.created_at_ms()),
            uploaded: value.uploaded,
            file_name: value.file_name,
            details: value.manifest.map(|manifest| BackupDetails {
                server_name: manifest.server_name,
                server_version: manifest.server_version,
                trigger: match manifest.trigger {
                    core::BackupTrigger::Manual => BackupTrigger::Manual,
                    core::BackupTrigger::Scheduled => BackupTrigger::Scheduled,
                    core::BackupTrigger::BeforeRestore => BackupTrigger::BeforeRestore,
                },
                includes_artwork: manifest.includes_artwork,
                users: manifest.users,
                libraries: manifest.libraries,
                titles: manifest.titles,
            }),
        }
    }
}

#[derive(Debug, SimpleObject)]
pub struct BackupSettings {
    frequency: BackupFrequency,
    weekday: JobWeekdayType,
    hour: u8,
    minute: u8,
    timezone: String,
    keep: u32,
    include_artwork: bool,
    /// Empty when backups go to the standard folder.
    directory: Option<String>,
}

#[derive(Debug, InputObject)]
pub struct BackupSettingsInput {
    frequency: BackupFrequency,
    weekday: JobWeekdayType,
    hour: u8,
    minute: u8,
    timezone: String,
    keep: u32,
    include_artwork: bool,
    directory: Option<String>,
}

impl From<core::BackupSettings> for BackupSettings {
    fn from(value: core::BackupSettings) -> Self {
        Self {
            frequency: match value.frequency {
                core::BackupFrequency::Off => BackupFrequency::Off,
                core::BackupFrequency::Daily => BackupFrequency::Daily,
                core::BackupFrequency::Weekly => BackupFrequency::Weekly,
            },
            weekday: value.weekday.into(),
            hour: value.hour,
            minute: value.minute,
            timezone: value.timezone,
            keep: value.keep,
            include_artwork: value.include_artwork,
            directory: value.directory,
        }
    }
}

impl From<BackupSettingsInput> for core::BackupSettings {
    fn from(value: BackupSettingsInput) -> Self {
        Self {
            frequency: match value.frequency {
                BackupFrequency::Off => core::BackupFrequency::Off,
                BackupFrequency::Daily => core::BackupFrequency::Daily,
                BackupFrequency::Weekly => core::BackupFrequency::Weekly,
            },
            weekday: value.weekday.into(),
            hour: value.hour,
            minute: value.minute,
            timezone: value.timezone,
            keep: value.keep,
            include_artwork: value.include_artwork,
            directory: value.directory,
        }
    }
}

#[derive(Debug, SimpleObject)]
pub struct RestoreResult {
    succeeded: bool,
    backup_file_name: String,
    backup_created_at_ms: Long,
    finished_at_ms: Long,
    message: Option<String>,
}

#[derive(Debug, SimpleObject)]
pub struct ServerBackups {
    /// Why this server cannot make backups itself, if it cannot.
    unsupported_reason: Option<String>,
    directory: String,
    settings: BackupSettings,
    backups: Vec<Backup>,
    running: bool,
    next_run_at_ms: Option<Long>,
    last_error: Option<String>,
    restore_pending: bool,
    last_restore: Option<RestoreResult>,
    /// Only the server owner may download, upload and restore, or change the folder.
    viewer_is_owner: bool,
}

#[derive(Default)]
pub struct BackupsQuery;

#[Object]
impl BackupsQuery {
    async fn server_backups(&self, ctx: &Context<'_>) -> async_graphql::Result<ServerBackups> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        blocking(move || {
            let overview = app.backup_overview(&actor)?;
            Ok(ServerBackups {
                viewer_is_owner: app.actor_is_owner(&actor)?,
                unsupported_reason: overview.unsupported_reason,
                directory: overview.directory,
                settings: overview.settings.into(),
                backups: overview.backups.into_iter().map(Into::into).collect(),
                running: overview.running,
                next_run_at_ms: overview.next_run_at_ms.map(Long),
                last_error: overview.last_error,
                restore_pending: overview.restore_pending,
                last_restore: overview.last_restore.map(|result| RestoreResult {
                    succeeded: result.succeeded,
                    backup_file_name: result.backup_file_name,
                    backup_created_at_ms: Long(result.backup_created_at_ms),
                    finished_at_ms: Long(result.finished_at_ms),
                    message: result.message,
                }),
            })
        })
        .await
    }
}

#[derive(Default)]
pub struct BackupsMutation;

#[Object]
impl BackupsMutation {
    /// Starts a backup. `serverBackups.running` turns false when it is done.
    async fn start_backup(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        blocking(move || app.start_backup_with_action(&action, &actor)).await?;
        Ok(true)
    }

    async fn delete_backup(
        &self,
        ctx: &Context<'_>,
        file_name: String,
    ) -> async_graphql::Result<bool> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        blocking(move || app.delete_backup_with_action(&action, &actor, &file_name)).await?;
        Ok(true)
    }

    async fn save_backup_settings(
        &self,
        ctx: &Context<'_>,
        input: BackupSettingsInput,
    ) -> async_graphql::Result<BackupSettings> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        blocking(move || app.save_backup_settings_with_action(&action, &actor, input.into()))
            .await
            .map(Into::into)
    }

    /// Returns a web address for the file that works for ten minutes.
    async fn create_backup_download(
        &self,
        ctx: &Context<'_>,
        file_name: String,
        #[graphql(secret)] password: String,
    ) -> async_graphql::Result<String> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        let ticket = blocking(move || {
            app.begin_backup_download_with_action(&action, &actor, &file_name, &password)
        })
        .await?;
        Ok(format!("/api/volt/backups/download/{ticket}"))
    }

    /// Replaces this server's data with the backup, then restarts the server.
    async fn restore_backup(
        &self,
        ctx: &Context<'_>,
        file_name: String,
        #[graphql(secret)] password: String,
    ) -> async_graphql::Result<bool> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let action = request_action(ctx).clone();
        let client = ctx
            .data_opt::<RequestClient>()
            .and_then(|request| request.client.as_ref())
            .map(|client| client.id);
        let restoring = app.clone();
        blocking(move || {
            restoring.restore_backup_with_action(
                &action,
                &actor,
                &file_name,
                Some(&password),
                client,
            )
        })
        .await?;
        restart_soon(app);
        Ok(true)
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> async_graphql::Result<T> {
    tokio::task::spawn_blocking(work)
        .await?
        .map_err(|error| async_graphql::Error::new(format!("{error:#}")))
}

pub(crate) fn restart_soon(app: Arc<App>) {
    tokio::spawn(async move {
        tokio::time::sleep(RESTART_DELAY).await;
        app.request_restart();
    });
}

pub(crate) async fn download(
    State(state): State<ApiState>,
    Path(ticket): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let app = state.app.clone();
    let found = tokio::task::spawn_blocking(move || {
        app.backup_download_path(&ticket, is_remote_request(peer))
    })
    .await;
    let Ok(Ok(path)) = found else {
        return (
            StatusCode::NOT_FOUND,
            "This download link has expired. Start the download again from the Backups page.",
        )
            .into_response();
    };
    // Backup names are made by VOLT from plain characters, but a file put in the folder
    // by hand can be called anything.
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(
            |c: char| !(c.is_ascii_alphanumeric() || "-_. ".contains(c)),
            "_",
        );
    match ServeFile::new(path).try_call(request).await {
        Ok(response) => {
            let mut response = response.into_response();
            let headers = response.headers_mut();
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
                headers.insert(CONTENT_DISPOSITION, value);
            }
            response
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Receives a backup file as the raw request body.
pub(crate) async fn upload(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Body,
) -> Response {
    let remote = is_remote_request(peer);
    let actor = match crate::schema::request_actor(&state.app, &headers, remote) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if !actor.is_authenticated() && !actor.is_system {
        return upload_error(
            StatusCode::UNAUTHORIZED,
            "Sign in again to upload a backup.",
        );
    }
    let app = state.app.clone();
    let starting = (app.clone(), actor.clone());
    let upload = match tokio::task::spawn_blocking(move || {
        starting.0.begin_backup_upload(&starting.1)
    })
    .await
    {
        Ok(Ok(upload)) => upload,
        Ok(Err(error)) => return upload_error(StatusCode::FORBIDDEN, &format!("{error:#}")),
        Err(error) => {
            warn!(%error, "backup upload task failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    if let Err(error) = receive(body, upload.path()).await {
        warn!(%error, "backup upload stopped");
        return upload_error(
            StatusCode::BAD_REQUEST,
            "The upload stopped before it was finished. Check the free space on the server and try again.",
        );
    }
    let action = app.http_action_context(remote);
    match tokio::task::spawn_blocking(move || {
        app.finish_backup_upload_with_action(&action, &actor, upload)
    })
    .await
    {
        Ok(Ok(backup)) => (
            StatusCode::OK,
            Json(json!({ "fileName": backup.file_name })),
        )
            .into_response(),
        Ok(Err(error)) => {
            warn!(error = format!("{error:#}"), "uploaded backup was refused");
            upload_error(StatusCode::UNPROCESSABLE_ENTITY, &error.to_string())
        }
        Err(error) => {
            warn!(%error, "backup upload task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn receive(body: Body, path: &std::path::Path) -> anyhow::Result<()> {
    let mut file = tokio::fs::OpenOptions::new().write(true).open(path).await?;
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        file.write_all(&chunk?).await?;
    }
    file.flush().await?;
    file.sync_all().await?;
    Ok(())
}

fn upload_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "message": message }))).into_response()
}
