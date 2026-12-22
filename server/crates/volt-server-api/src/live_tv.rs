use crate::context::{app_context, request_actor};
use crate::schema::ApiState;
use async_graphql::{Context, Json, Object};
use axum::{
    body::Body,
    extract::{ConnectInfo, Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::Value;
use tokio_util::io::ReaderStream;
mod types;
use crate::long::Long;
use types::{
    KodiMenuEntry, LiveTvConfiguration, LiveTvRecording, LiveTvSession, LiveTvStatus, typed,
};
// Each typed field below asks the JSON field it replaces, so both answer from the same
// code and refuse the same callers. The JSON fields stay for apps that are already installed.
#[derive(Default)]
pub struct LiveTvQuery;
#[derive(Default)]
pub struct LiveTvMutation;
#[Object]
impl LiveTvQuery {
    #[graphql(deprecation = "Use `liveTvRecordingList`, which has a typed answer.")]
    async fn live_tv_recordings(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx)
                .app
                .live_tv_recordings(request_actor(ctx))?,
        ))
    }
    #[graphql(deprecation = "Use `kodiMenuEntries`, which has a typed answer.")]
    async fn kodi_menu(
        &self,
        ctx: &Context<'_>,
        source_id: String,
        folder: String,
    ) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || app.kodi_menu(&actor, &source_id, &folder))
                .await
                .map_err(|_| async_graphql::Error::new("Kodi menu request failed"))??,
        ))
    }
    #[graphql(deprecation = "Use `liveTvStatus`, which has a typed answer.")]
    async fn live_tv(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = false)] guide: bool,
        #[graphql(default = false)] refresh: bool,
    ) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || {
                if guide {
                    app.refresh_live_tv_guide(&actor, refresh)
                } else {
                    app.live_tv_guide(&actor, false)
                }
            })
            .await
            .map_err(|_| async_graphql::Error::new("Live TV request failed"))??,
        ))
    }
    #[graphql(deprecation = "Use `liveTvConfiguration`, which has a typed answer.")]
    async fn live_tv_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx).app.live_tv_settings(request_actor(ctx))?,
        ))
    }
    /// Whether this profile can watch Live TV. `guide` adds the channels and their
    /// programmes, and `refresh` first asks the tuners for new ones.
    async fn live_tv_status(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = false)] guide: bool,
        #[graphql(default = false)] refresh: bool,
    ) -> async_graphql::Result<LiveTvStatus> {
        typed(self.live_tv(ctx, guide, refresh).await?.0)
    }
    /// How Live TV is set up. For administrators.
    async fn live_tv_configuration(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        typed(self.live_tv_settings(ctx).await?.0)
    }
    /// The caller's own recordings, or everyone's for an administrator.
    async fn live_tv_recording_list(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<LiveTvRecording>> {
        typed(self.live_tv_recordings(ctx).await?.0)
    }
    /// A menu of a hosted video add-on: `root`, `home`, `live` or the id of a folder.
    async fn kodi_menu_entries(
        &self,
        ctx: &Context<'_>,
        source_id: String,
        folder: String,
    ) -> async_graphql::Result<Vec<KodiMenuEntry>> {
        typed(self.kodi_menu(ctx, source_id, folder).await?.0)
    }
}
#[Object]
impl LiveTvMutation {
    #[graphql(deprecation = "Use `saveLiveTvDvrSettings`, which has a typed answer.")]
    async fn configure_live_tv_dvr(
        &self,
        ctx: &Context<'_>,
        directory: String,
        pre_padding_minutes: i32,
        post_padding_minutes: i32,
        retention_days: i32,
    ) -> async_graphql::Result<Json<Value>> {
        Ok(Json(app_context(ctx).app.configure_live_tv_dvr(
            request_actor(ctx),
            directory,
            pre_padding_minutes,
            post_padding_minutes,
            retention_days,
        )?))
    }
    #[graphql(deprecation = "Use `recordLiveTvProgramme`, which has a typed answer.")]
    async fn schedule_live_tv_recording(
        &self,
        ctx: &Context<'_>,
        channel_id: String,
        starts_at: String,
    ) -> async_graphql::Result<Json<Value>> {
        let start = starts_at
            .parse::<i64>()
            .map_err(|_| async_graphql::Error::new("Invalid programme start time"))?;
        Ok(Json(app_context(ctx).app.schedule_live_tv_recording(
            request_actor(ctx),
            &channel_id,
            start,
        )?))
    }
    #[graphql(deprecation = "Use `stopLiveTvRecording`, which has a typed answer.")]
    async fn cancel_live_tv_recording(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx)
                .app
                .cancel_live_tv_recording(request_actor(ctx), &id)?,
        ))
    }
    async fn delete_live_tv_recording(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<bool> {
        Ok(app_context(ctx)
            .app
            .delete_live_tv_recording(request_actor(ctx), &id)?)
    }
    async fn manage_kodi(
        &self,
        ctx: &Context<'_>,
        source_id: String,
        action: String,
        value: String,
    ) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || {
                app.manage_kodi(&actor, &source_id, &action, &value)
            })
            .await
            .map_err(|_| async_graphql::Error::new("Kodi repository request failed"))??,
        ))
    }
    #[graphql(deprecation = "Use `saveLiveTvConfiguration`, which has a typed answer.")]
    async fn configure_live_tv(
        &self,
        ctx: &Context<'_>,
        enabled: bool,
        free_provider: String,
    ) -> async_graphql::Result<Json<Value>> {
        Ok(Json(app_context(ctx).app.configure_live_tv(
            request_actor(ctx),
            enabled,
            free_provider,
        )?))
    }
    #[graphql(deprecation = "Use `connectLiveTvSource`, which has a typed answer.")]
    async fn add_live_tv_source(
        &self,
        ctx: &Context<'_>,
        name: String,
        kind: String,
        url: String,
        guide_url: Option<String>,
        #[graphql(default = false)] device_guide: bool,
        #[graphql(default = 1)] simultaneous: i32,
    ) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || {
                app.add_live_tv_source(
                    &actor,
                    name,
                    kind,
                    url,
                    guide_url,
                    device_guide,
                    simultaneous,
                )
            })
            .await
            .map_err(|_| async_graphql::Error::new("Tuner connection failed"))??,
        ))
    }
    #[graphql(deprecation = "Use `disconnectLiveTvSource`, which has a typed answer.")]
    async fn remove_live_tv_source(
        &self,
        ctx: &Context<'_>,
        source_id: String,
    ) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx)
                .app
                .remove_live_tv_source(request_actor(ctx), &source_id)?,
        ))
    }
    #[graphql(deprecation = "Use `refreshLiveTvSources`, which has a typed answer.")]
    async fn refresh_live_tv(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || app.refresh_live_tv(&actor))
                .await
                .map_err(|_| async_graphql::Error::new("Guide refresh failed"))??,
        ))
    }
    #[graphql(deprecation = "Use `startLiveTvSession`, which has a typed answer.")]
    async fn start_live_tv(
        &self,
        ctx: &Context<'_>,
        channel_id: String,
    ) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || app.start_live_tv(&actor, &channel_id))
                .await
                .map_err(|_| async_graphql::Error::new("Channel could not start"))??,
        ))
    }
    async fn stop_live_tv(
        &self,
        ctx: &Context<'_>,
        session_id: String,
    ) -> async_graphql::Result<bool> {
        Ok(app_context(ctx)
            .app
            .stop_live_tv(request_actor(ctx), &session_id)?)
    }
    async fn save_live_tv_configuration(
        &self,
        ctx: &Context<'_>,
        enabled: bool,
        free_provider: String,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        typed(self.configure_live_tv(ctx, enabled, free_provider).await?.0)
    }
    async fn connect_live_tv_source(
        &self,
        ctx: &Context<'_>,
        name: String,
        kind: String,
        url: String,
        guide_url: Option<String>,
        #[graphql(default = false)] device_guide: bool,
        #[graphql(default = 1)] simultaneous: i32,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        typed(
            self.add_live_tv_source(
                ctx,
                name,
                kind,
                url,
                guide_url,
                device_guide,
                simultaneous,
            )
            .await?
            .0,
        )
    }
    async fn disconnect_live_tv_source(
        &self,
        ctx: &Context<'_>,
        source_id: String,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        typed(self.remove_live_tv_source(ctx, source_id).await?.0)
    }
    /// Reads the channels and guide of every tuner again.
    async fn refresh_live_tv_sources(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        typed(self.refresh_live_tv(ctx).await?.0)
    }
    async fn save_live_tv_dvr_settings(
        &self,
        ctx: &Context<'_>,
        directory: String,
        pre_padding_minutes: i32,
        post_padding_minutes: i32,
        retention_days: i32,
    ) -> async_graphql::Result<LiveTvConfiguration> {
        let saved = self
            .configure_live_tv_dvr(
                ctx,
                directory,
                pre_padding_minutes,
                post_padding_minutes,
                retention_days,
            )
            .await?;
        typed(saved.0)
    }
    /// Records the programme that starts on this channel at `startsAt`.
    async fn record_live_tv_programme(
        &self,
        ctx: &Context<'_>,
        channel_id: String,
        starts_at: Long<i64>,
    ) -> async_graphql::Result<LiveTvRecording> {
        let start = starts_at.0.to_string();
        typed(self.schedule_live_tv_recording(ctx, channel_id, start).await?.0)
    }
    /// Cancels a recording that is planned or running.
    async fn stop_live_tv_recording(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<LiveTvRecording> {
        typed(self.cancel_live_tv_recording(ctx, id).await?.0)
    }
    /// Plays a channel, or a finished recording as `recording:` and its id.
    async fn start_live_tv_session(
        &self,
        ctx: &Context<'_>,
        channel_id: String,
    ) -> async_graphql::Result<LiveTvSession> {
        typed(self.start_live_tv(ctx, channel_id).await?.0)
    }
}
pub(crate) async fn stream(
    State(state): State<ApiState>,
    Path((id, name)): Path<(String, String)>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
) -> Response {
    // A short-lived random playback grant is rechecked against the current
    // account/profile/settings for every playlist and segment request.
    let app = state.app.clone();
    let file_name = name.clone();
    let ticket = id.clone();
    let path = match tokio::task::spawn_blocking(move || {
        app.live_tv_file(&ticket, &file_name, crate::schema::is_away_from_home(peer))
    })
    .await
    {
        Ok(Ok(path)) => path,
        Ok(Err(error)) => return stream_error(error),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let began = std::time::Instant::now();
    while !path.is_file() && began.elapsed() < std::time::Duration::from_secs(15) {
        if let Some(stream) = volt_server_core::live_tv::stream::get(&id) {
            let failure = stream.error.lock().unwrap().clone();
            if let Some(message) = failure {
                return stream_error(anyhow::anyhow!(
                    volt_server_core::live_tv::stream::StreamUnavailable(message)
                ));
            }
        } else {
            return StatusCode::GONE.into_response();
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // Permissions can change while the first segment is being generated.
    let app = state.app.clone();
    let file_name = name.clone();
    match tokio::task::spawn_blocking(move || {
        app.live_tv_file(&id, &file_name, crate::schema::is_away_from_home(peer))
    })
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => return stream_error(error),
        _ => return StatusCode::NOT_FOUND.into_response(),
    }
    let file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "Channel is starting or no signal is available",
            )
                .into_response();
        }
    };
    Response::builder()
        .header(
            header::CONTENT_TYPE,
            if name.ends_with(".m3u8") {
                "application/vnd.apple.mpegurl"
            } else {
                "video/mp2t"
            },
        )
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("referrer-policy", "no-referrer")
        .header("x-content-type-options", "nosniff")
        .body(Body::from_stream(ReaderStream::new(file)))
        .unwrap()
}

fn stream_error(error: anyhow::Error) -> Response {
    if let Some(error) =
        error.downcast_ref::<volt_server_core::live_tv::stream::StreamUnavailable>()
    {
        return (
            StatusCode::BAD_GATEWAY,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(serde_json::json!({"error":error.0})),
        )
            .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}
