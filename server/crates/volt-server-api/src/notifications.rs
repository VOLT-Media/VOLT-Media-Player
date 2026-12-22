//! `/api/volt/notifications`: the inbox, its settings, and where alerts are sent.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::notifications::model::{
    Notification, NotificationPreferences, WebPushSubscription,
};
use volt_server_core::notifications::service::AppFeed;

use crate::schema::{ApiState, is_away_from_home, request_actor};

const MAX_SHOWN: usize = 200;

/// For clients this server accepts.
pub(crate) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/volt/notifications", get(inbox))
        .route("/api/volt/notifications/read", post(read))
        .route("/api/volt/notifications/remove", post(remove))
        .route("/api/volt/notifications/preferences", post(preferences))
        .route(
            "/api/volt/notifications/series/{series_id}",
            get(series).post(follow_series),
        )
        .route("/api/volt/notifications/browser", post(register_browser))
        .route(
            "/api/volt/notifications/browser/remove",
            post(remove_browser),
        )
        .route("/api/volt/notifications/browser/test", post(test_browser))
        .route("/api/volt/notifications/app", post(register_app))
        .route("/api/volt/notifications/app/remove", post(remove_app))
        .route("/api/volt/player-page/{item_ref}", get(player_page))
        .route("/api/volt/server-problems", get(server_problems))
}

/// For phone apps in the background, which only have the key they were given.
pub(crate) fn feed_route() -> Router<ApiState> {
    Router::new().route("/api/volt/notifications/feed", post(feed))
}

/// Who asks, taken from the request.
struct Caller {
    app: Arc<App>,
    headers: HeaderMap,
    away: bool,
}

impl FromRequestParts<ApiState> for Caller {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &ApiState,
    ) -> Result<Self, Self::Rejection> {
        let ConnectInfo(peer) = ConnectInfo::<SocketAddr>::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(Self {
            app: state.app.clone(),
            headers: parts.headers.clone(),
            away: is_away_from_home(peer),
        })
    }
}

impl Caller {
    /// Runs `work` for a signed-in person, away from the async threads because it
    /// waits for the database.
    async fn run(
        self,
        work: impl FnOnce(&App, &ActorContext) -> anyhow::Result<Response> + Send + 'static,
    ) -> Response {
        in_background(self.app, move |app| {
            let actor = match request_actor(app, &self.headers, self.away) {
                Ok(actor) => actor,
                Err(response) => return Ok(response),
            };
            if actor.session_id().is_none() {
                return Ok(refusal(
                    StatusCode::UNAUTHORIZED,
                    "Sign in to see notifications.",
                ));
            }
            work(app, &actor)
        })
        .await
    }
}

async fn in_background(
    app: Arc<App>,
    work: impl FnOnce(&Arc<App>) -> anyhow::Result<Response> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(move || work(&app)).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => {
            tracing::warn!(error = format!("{error:#}"), "notification request failed");
            refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong. Try again.",
            )
        }
        Err(error) => {
            tracing::error!(%error, "notification request stopped");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn refusal(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn done() -> anyhow::Result<Response> {
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn not_found() -> Response {
    refusal(StatusCode::NOT_FOUND, "This title isn't available.")
}

fn described(notification: &Notification) -> Value {
    json!({
        "id": notification.id,
        "kind": notification.kind,
        "group": notification.group,
        "title": notification.title,
        "body": notification.body,
        "link": notification.link,
        "updatedAtMs": notification.updated_at_ms,
        "read": notification.read,
    })
}

async fn inbox(caller: Caller) -> Response {
    caller
        .run(|app, actor| {
            let inbox = app.notification_inbox(actor)?;
            let notifications: Vec<_> = inbox
                .notifications
                .iter()
                .map(|entry| {
                    let mut described = described(&entry.notification);
                    described["posterUrl"] = json!(entry.poster_url);
                    described
                })
                .collect();
            Ok(Json(json!({
                "notifications": notifications,
                "preferences": inbox.preferences,
                "hearsServerProblems": inbox.hears_server_problems,
                "hearsPlugins": inbox.hears_plugins,
                "pushPublicKey": inbox.push_public_key,
                "browserRegistered": inbox.browser_registered,
                "appRegistered": inbox.app_registered,
            }))
            .into_response())
        })
        .await
}

/// One notification, or all of them when there is no id.
#[derive(Deserialize)]
struct Selection {
    id: Option<String>,
}

async fn read(caller: Caller, Json(selection): Json<Selection>) -> Response {
    caller
        .run(|app, actor| {
            app.read_notifications(actor, selection.id)?;
            done()
        })
        .await
}

async fn remove(caller: Caller, Json(selection): Json<Selection>) -> Response {
    caller
        .run(|app, actor| {
            app.remove_notifications(actor, selection.id)?;
            done()
        })
        .await
}

async fn preferences(caller: Caller, Json(preferences): Json<NotificationPreferences>) -> Response {
    caller
        .run(move |app, actor| {
            app.save_notification_preferences(actor, preferences)?;
            done()
        })
        .await
}

async fn series(caller: Caller, Path(series_id): Path<String>) -> Response {
    caller
        .run(move |app, actor| {
            Ok(app
                .series_alerts(actor, &series_id)?
                .map_or_else(not_found, |alerts| Json(alerts).into_response()))
        })
        .await
}

#[derive(Deserialize)]
struct Follow {
    following: bool,
}

async fn follow_series(
    caller: Caller,
    Path(series_id): Path<String>,
    Json(follow): Json<Follow>,
) -> Response {
    caller
        .run(move |app, actor| {
            if app.follow_series(actor, &series_id, follow.following)? {
                done()
            } else {
                Ok(not_found())
            }
        })
        .await
}

async fn register_browser(
    caller: Caller,
    Json(subscription): Json<WebPushSubscription>,
) -> Response {
    caller
        .run(|app, actor| {
            if let Err(error) = app.register_browser_alerts(actor, subscription) {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "browser alerts not registered"
                );
                return Ok(refusal(
                    StatusCode::BAD_REQUEST,
                    "This browser's alerts can't be used here.",
                ));
            }
            done()
        })
        .await
}

async fn remove_browser(caller: Caller) -> Response {
    caller
        .run(|app, actor| {
            app.remove_browser_alerts(actor)?;
            done()
        })
        .await
}

async fn test_browser(caller: Caller) -> Response {
    caller
        .run(|app, actor| match app.test_browser_alerts(actor) {
            Ok(true) => done(),
            Ok(false) => Ok(refusal(
                StatusCode::CONFLICT,
                "Turn alerts on for this browser again.",
            )),
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "test alert not sent");
                Ok(refusal(
                    StatusCode::BAD_GATEWAY,
                    "The server couldn't reach this browser's push service. Check that the server is connected to the internet.",
                ))
            }
        })
        .await
}

async fn register_app(caller: Caller) -> Response {
    caller
        .run(|app, actor| {
            let token = app.register_app_alerts(actor)?;
            Ok(Json(json!({ "token": token })).into_response())
        })
        .await
}

async fn remove_app(caller: Caller) -> Response {
    caller
        .run(|app, actor| {
            app.remove_app_alerts(actor)?;
            done()
        })
        .await
}

async fn player_page(caller: Caller, Path(item_ref): Path<String>) -> Response {
    caller
        .run(move |app, actor| {
            Ok(app
                .player_page_path(actor, &item_ref)?
                .map_or_else(not_found, |path| {
                    Json(json!({ "path": path })).into_response()
                }))
        })
        .await
}

async fn server_problems(caller: Caller) -> Response {
    caller
        .run(|app, actor| {
            let Some(problems) = app.open_server_problems(actor)? else {
                return Ok(refusal(
                    StatusCode::FORBIDDEN,
                    "You don't have access to this.",
                ));
            };
            Ok(Json(json!({ "problems": problems.iter().map(|open| json!({
                "code": open.problem.code,
                "key": open.problem.key,
                "title": open.problem.title,
                "message": open.problem.message,
                "raisedAtMs": open.raised_at_ms,
            })).collect::<Vec<_>>() }))
            .into_response())
        })
        .await
}

#[derive(Deserialize)]
struct FeedRequest {
    token: String,
    /// Alerts from earlier answers that the app has shown.
    #[serde(default)]
    shown: Vec<String>,
}

async fn feed(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(mut request): Json<FeedRequest>,
) -> Response {
    let away = is_away_from_home(peer);
    request.shown.truncate(MAX_SHOWN);
    in_background(state.app, move |app| {
        Ok(
            match app.app_alert_feed(&request.token, request.shown, away)? {
                AppFeed::Unknown => refusal(
                    StatusCode::UNAUTHORIZED,
                    "Alerts are no longer on for this app.",
                ),
                AppFeed::AwayFromHome => refusal(
                    StatusCode::FORBIDDEN,
                    "This account can only be used at home.",
                ),
                AppFeed::Alerts(alerts) => Json(json!({
                    "notifications": alerts.iter().map(described).collect::<Vec<_>>(),
                }))
                .into_response(),
            },
        )
    })
    .await
}
