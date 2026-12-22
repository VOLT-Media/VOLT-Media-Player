//! The "Titles & artwork" admin page and cast lists.

pub mod mutation;
pub mod query;
pub mod routes;
pub mod types;

use std::sync::Arc;

use async_graphql::{Context, Error, Result};
use volt_server_core::App;
use volt_server_core::audit::model::ActionContext;
use volt_server_core::authz::model::ActorContext;

use crate::context::{app_context, request_action, request_actor};

/// Runs work that reads the database, a metadata source or pictures off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    ctx: &Context<'_>,
    work: impl FnOnce(Arc<App>, ActionContext, ActorContext) -> anyhow::Result<T> + Send + 'static,
) -> Result<T> {
    let app = app_context(ctx).app.clone();
    let action = request_action(ctx).clone();
    let actor = request_actor(ctx).clone();
    tokio::task::spawn_blocking(move || work(app, action, actor))
        .await
        .map_err(|_| Error::new("The server could not finish this request."))?
        .map_err(|error| Error::new(error.to_string()))
}
