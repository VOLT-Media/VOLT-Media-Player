//! Installing plugins and using their pages.

use std::net::SocketAddr;

use async_graphql::{Context, Json, Object, Result};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use volt_plugin_api::view::{ActionResult, View};
use volt_server_core::audit::model::ActionContext;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::plugins::model::{InstalledPlugin, OpenablePage, PageVisit};
use volt_server_core::App;

use crate::context::RequestClient;
use crate::schema::{ApiState, is_remote_request};
use crate::television::{RequestDisplay, is_television};
use crate::titles::blocking;

/// A little more than a plugin may have, so that a larger one gets a clear answer.
pub(crate) const MAX_UPLOAD_BYTES: usize = 9 * 1024 * 1024;

#[derive(Default)]
pub struct PluginsQuery;

#[Object]
impl PluginsQuery {
    /// Owner only.
    async fn installed_plugins(&self, ctx: &Context<'_>) -> Result<Json<Vec<InstalledPlugin>>> {
        blocking(ctx, |app, _, actor| app.installed_plugins(&actor)).await.map(Json)
    }

    /// The plugin pages the signed-in person can open.
    async fn plugin_pages(&self, ctx: &Context<'_>, language: String) -> Result<Json<Vec<OpenablePage>>> {
        let visit = visit(ctx, language);
        blocking(ctx, move |app, _, actor| app.plugin_pages(&actor, &visit)).await.map(Json)
    }

    /// What a plugin's page says now. `query` holds what its address says after the `?`.
    async fn plugin_page(
        &self,
        ctx: &Context<'_>,
        plugin: String,
        page: String,
        language: String,
        query: Option<Json<Value>>,
    ) -> Result<Json<View>> {
        let visit = visit(ctx, language);
        blocking(ctx, move |app, _, actor| {
            app.open_plugin_page(&actor, &visit, &plugin, &page, &or_empty(query))
        })
        .await
        .map(Json)
    }
}

#[derive(Default)]
pub struct PluginsMutation;

#[Object]
impl PluginsMutation {
    /// Does what a button or a form on a plugin's page stands for.
    #[allow(clippy::too_many_arguments)]
    async fn run_plugin_action(
        &self,
        ctx: &Context<'_>,
        plugin: String,
        page: String,
        action: String,
        language: String,
        values: Option<Json<Value>>,
        query: Option<Json<Value>>,
    ) -> Result<Json<ActionResult>> {
        let visit = visit(ctx, language);
        blocking(ctx, move |app, _, actor| {
            let (values, query) = (or_empty(values), or_empty(query));
            app.run_plugin_action(&actor, &visit, &plugin, &page, &action, &values, &query)
        })
        .await
        .map(Json)
    }

    /// Owner only.
    async fn set_plugin_enabled(&self, ctx: &Context<'_>, id: String, enabled: bool) -> Result<bool> {
        blocking(ctx, move |app, action, actor| app.set_plugin_enabled(&action, &actor, &id, enabled))
            .await
            .map(|()| true)
    }

    /// Removes a plugin with everything it remembers. Owner only.
    async fn remove_plugin(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        blocking(ctx, move |app, action, actor| app.remove_plugin(&action, &actor, &id))
            .await
            .map(|()| true)
    }
}

fn visit(ctx: &Context<'_>, language: String) -> PageVisit {
    let television = is_television(ctx.data_opt::<RequestDisplay>(), ctx.data_opt::<RequestClient>());
    PageVisit { language, television }
}

fn or_empty(value: Option<Json<Value>>) -> Value {
    value.map_or_else(|| json!({}), |Json(value)| value)
}

/// Says what is in a zip, without installing it.
pub(crate) async fn inspect(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    zip: Bytes,
) -> Response {
    receive(state, peer, &headers, move |app, _, actor| {
        app.inspect_plugin(actor, &zip).and_then(|offered| Ok(serde_json::to_value(offered)?))
    })
    .await
}

/// Installs the plugin in a zip, or updates it.
pub(crate) async fn install(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    zip: Bytes,
) -> Response {
    receive(state, peer, &headers, move |app, action, actor| {
        app.install_plugin(action, actor, &zip).map(|id| json!({ "id": id }))
    })
    .await
}

async fn receive(
    state: ApiState,
    peer: SocketAddr,
    headers: &HeaderMap,
    work: impl FnOnce(&App, &ActionContext, &ActorContext) -> anyhow::Result<Value> + Send + 'static,
) -> Response {
    let remote = is_remote_request(peer);
    let actor = match crate::schema::request_actor(&state.app, headers, remote) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let app = state.app.clone();
    let action = app.http_action_context(remote);
    let done = tokio::task::spawn_blocking(move || {
        app.ensure_owner(&actor).map_err(|error| (StatusCode::FORBIDDEN, error))?;
        work(&app, &action, &actor).map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error))
    })
    .await;
    match done {
        Ok(Ok(answer)) => axum::Json(answer).into_response(),
        Ok(Err((status, error))) => {
            (status, axum::Json(json!({ "message": error.to_string() }))).into_response()
        }
        Err(error) => {
            tracing::warn!(%error, "receiving a plugin failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
