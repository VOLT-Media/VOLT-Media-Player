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
#[derive(Default)]
pub struct LiveTvQuery;
#[derive(Default)]
pub struct LiveTvMutation;
#[Object]
impl LiveTvQuery {
    async fn live_tv_recordings(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx)
                .app
                .live_tv_recordings(request_actor(ctx))?,
        ))
    }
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
    async fn live_tv_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        Ok(Json(
            app_context(ctx).app.live_tv_settings(request_actor(ctx))?,
        ))
    }
}
#[Object]
impl LiveTvMutation {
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
    async fn refresh_live_tv(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<Value>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(Json(
            tokio::task::spawn_blocking(move || app.refresh_live_tv(&actor))
                .await
                .map_err(|_| async_graphql::Error::new("Guide refresh failed"))??,
        ))
    }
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
