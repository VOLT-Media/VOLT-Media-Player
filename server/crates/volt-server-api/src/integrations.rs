use async_graphql::{Context, Enum, InputObject, Json, Object, Result};
use volt_server_core::integrations::trakt::{TraktOptions, TraktServerSettings, TraktStatus};
use volt_server_core::integrations::webhooks::{
    Delivery, EVENT_TYPES, Webhook, WebhookFormat, WebhookInput, WebhookSecret,
};

use crate::context::{app_context, request_action, request_actor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "WebhookFormat")]
pub enum WebhookFormatType {
    Json,
    Discord,
    Slack,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "WebhookInput")]
pub struct WebhookInputType {
    pub name: String,
    pub url: String,
    pub format: WebhookFormatType,
    pub events: Vec<String>,
    /// The address is a device at home, not a service on the internet.
    #[graphql(default)]
    pub allow_home_network: bool,
    #[graphql(default = true)]
    pub enabled: bool,
}

impl From<WebhookInputType> for WebhookInput {
    fn from(input: WebhookInputType) -> Self {
        Self {
            name: input.name,
            url: input.url,
            format: match input.format {
                WebhookFormatType::Json => WebhookFormat::Json,
                WebhookFormatType::Discord => WebhookFormat::Discord,
                WebhookFormatType::Slack => WebhookFormat::Slack,
            },
            events: input.events,
            allow_home_network: input.allow_home_network,
            enabled: input.enabled,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "TraktOptionsInput")]
pub struct TraktOptionsInput {
    pub scrobble: bool,
    pub sync_watched: bool,
    pub remove_unwatched: bool,
    pub sync_ratings: bool,
}

#[derive(Default)]
pub struct IntegrationsQuery;

#[Object]
impl IntegrationsQuery {
    /// Addresses this server tells about events. Owner only.
    async fn webhooks(&self, ctx: &Context<'_>) -> Result<Json<Vec<Webhook>>> {
        app_context(ctx).app.webhooks(request_actor(ctx)).map(Json).map_err(plain)
    }

    async fn webhook_event_types(&self) -> Vec<&'static str> {
        EVENT_TYPES.to_vec()
    }

    /// The newest deliveries of one webhook. Owner only.
    async fn webhook_deliveries(&self, ctx: &Context<'_>, id: String) -> Result<Json<Vec<Delivery>>> {
        app_context(ctx)
            .app
            .webhook_deliveries(request_actor(ctx), &id)
            .map(Json)
            .map_err(plain)
    }

    /// The server's connection to Trakt. Owner only.
    async fn trakt_server_settings(&self, ctx: &Context<'_>) -> Result<Json<TraktServerSettings>> {
        app_context(ctx)
            .app
            .trakt_server_settings(request_actor(ctx))
            .map(Json)
            .map_err(plain)
    }

    /// The signed-in person's own Trakt account.
    async fn trakt_status(&self, ctx: &Context<'_>) -> Result<Json<TraktStatus>> {
        app_context(ctx).app.trakt_status(request_actor(ctx)).map(Json).map_err(plain)
    }
}

#[derive(Default)]
pub struct IntegrationsMutation;

#[Object]
impl IntegrationsMutation {
    /// The answer holds the signing secret, which is not shown again.
    async fn create_webhook(
        &self,
        ctx: &Context<'_>,
        input: WebhookInputType,
    ) -> Result<Json<WebhookSecret>> {
        app_context(ctx)
            .app
            .create_webhook(request_action(ctx), request_actor(ctx), input.into())
            .await
            .map(Json)
            .map_err(plain)
    }

    async fn update_webhook(
        &self,
        ctx: &Context<'_>,
        id: String,
        input: WebhookInputType,
    ) -> Result<bool> {
        app_context(ctx)
            .app
            .update_webhook(request_action(ctx), request_actor(ctx), &id, input.into())
            .await
            .map(|()| true)
            .map_err(plain)
    }

    async fn delete_webhook(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        app_context(ctx)
            .app
            .delete_webhook(request_action(ctx), request_actor(ctx), &id)
            .map(|()| true)
            .map_err(plain)
    }

    /// The old secret stops working at once.
    async fn replace_webhook_secret(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> Result<Json<WebhookSecret>> {
        app_context(ctx)
            .app
            .replace_webhook_secret(request_action(ctx), request_actor(ctx), &id)
            .map(Json)
            .map_err(plain)
    }

    /// Sends a test message now and answers with how it went.
    async fn test_webhook(&self, ctx: &Context<'_>, id: String) -> Result<Json<Delivery>> {
        app_context(ctx)
            .app
            .test_webhook(request_actor(ctx), &id)
            .await
            .map(Json)
            .map_err(plain)
    }

    async fn resend_webhook_delivery(&self, ctx: &Context<'_>, delivery_id: String) -> Result<bool> {
        app_context(ctx)
            .app
            .resend_webhook_delivery(request_actor(ctx), &delivery_id)
            .map(|()| true)
            .map_err(plain)
    }

    /// An empty Client ID removes the one that was entered.
    async fn set_trakt_client_id(
        &self,
        ctx: &Context<'_>,
        client_id: String,
    ) -> Result<Json<TraktServerSettings>> {
        app_context(ctx)
            .app
            .set_trakt_client_id(request_action(ctx), request_actor(ctx), &client_id)
            .await
            .map(Json)
            .map_err(plain)
    }

    /// Gets a code to enter on Trakt's site. Follow it with the `traktStatus` query.
    async fn start_trakt_link(&self, ctx: &Context<'_>) -> Result<Json<TraktStatus>> {
        app_context(ctx)
            .app
            .start_trakt_link(request_actor(ctx))
            .await
            .map(Json)
            .map_err(plain)
    }

    async fn cancel_trakt_link(&self, ctx: &Context<'_>) -> Result<Json<TraktStatus>> {
        app_context(ctx).app.cancel_trakt_link(request_actor(ctx)).map(Json).map_err(plain)
    }

    async fn set_trakt_options(
        &self,
        ctx: &Context<'_>,
        options: TraktOptionsInput,
    ) -> Result<Json<TraktStatus>> {
        let options = TraktOptions {
            scrobble: options.scrobble,
            sync_watched: options.sync_watched,
            remove_unwatched: options.remove_unwatched,
            sync_ratings: options.sync_ratings,
        };
        app_context(ctx)
            .app
            .set_trakt_options(request_actor(ctx), options)
            .map(Json)
            .map_err(plain)
    }

    async fn sync_trakt_now(&self, ctx: &Context<'_>) -> Result<Json<TraktStatus>> {
        app_context(ctx).app.sync_trakt_now(request_actor(ctx)).map(Json).map_err(plain)
    }

    async fn unlink_trakt(&self, ctx: &Context<'_>) -> Result<Json<TraktStatus>> {
        app_context(ctx)
            .app
            .unlink_trakt(request_actor(ctx))
            .await
            .map(Json)
            .map_err(plain)
    }
}

fn plain(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
