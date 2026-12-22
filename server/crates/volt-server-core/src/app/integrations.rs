use anyhow::{Result, anyhow, bail};
use serde_json::json;
use volt_model::identity::ids::UserId;
use volt_model::operations::{INTEGRATION_CHANGED_TOPIC, IntegrationChanged};

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::integrations::trakt::{TraktOptions, TraktServerSettings, TraktStatus};
use crate::integrations::webhooks::{Delivery, Webhook, WebhookInput, WebhookSecret};

/// Webhooks and the server's Trakt setup belong to the owner alone: a webhook makes this
/// server contact any address, and its payload says what everybody watches.
impl App {
    /// Called by the web server once it knows where it listens.
    pub fn set_http_port(&self, port: u16) {
        self.integrations.webhooks().set_own_port(port);
        self.single_sign_on.set_own_port(port);
        self.plugin_runtime.set_own_port(port);
    }

    pub fn webhooks(&self, actor: &ActorContext) -> Result<Vec<Webhook>> {
        self.ensure_owner(actor)?;
        self.integrations.webhooks().list()
    }

    pub fn webhook_deliveries(&self, actor: &ActorContext, id: &str) -> Result<Vec<Delivery>> {
        self.ensure_owner(actor)?;
        self.integrations.webhooks().deliveries(id)
    }

    pub async fn create_webhook(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        input: WebhookInput,
    ) -> Result<WebhookSecret> {
        self.owner_changes(context, actor, "create_webhook")?;
        let created = self.integrations.webhooks().create(input).await?;
        self.record_integration_change(context, actor, "webhook", "created", &created.id)?;
        Ok(created)
    }

    pub async fn update_webhook(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        input: WebhookInput,
    ) -> Result<()> {
        self.owner_changes(context, actor, "update_webhook")?;
        self.integrations.webhooks().update(id, input).await?;
        self.record_integration_change(context, actor, "webhook", "updated", id)
    }

    pub fn delete_webhook(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<()> {
        self.owner_changes(context, actor, "delete_webhook")?;
        self.integrations.webhooks().delete(id)?;
        self.record_integration_change(context, actor, "webhook", "deleted", id)
    }

    pub fn replace_webhook_secret(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<WebhookSecret> {
        self.owner_changes(context, actor, "replace_webhook_secret")?;
        let replaced = self.integrations.webhooks().replace_secret(id)?;
        self.record_integration_change(context, actor, "webhook", "secret_replaced", id)?;
        Ok(replaced)
    }

    pub async fn test_webhook(&self, actor: &ActorContext, id: &str) -> Result<Delivery> {
        self.ensure_owner(actor)?;
        self.integrations.webhooks().test(id).await
    }

    pub fn resend_webhook_delivery(&self, actor: &ActorContext, delivery_id: &str) -> Result<()> {
        self.ensure_owner(actor)?;
        self.integrations.webhooks().resend(delivery_id)
    }

    pub fn trakt_server_settings(&self, actor: &ActorContext) -> Result<TraktServerSettings> {
        self.ensure_owner(actor)?;
        self.integrations.trakt().server_settings()
    }

    pub async fn set_trakt_client_id(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        client_id: &str,
    ) -> Result<TraktServerSettings> {
        self.owner_changes(context, actor, "set_trakt_client_id")?;
        let settings = self.integrations.trakt().set_client_id(client_id).await?;
        let change = if settings.client_id.is_some() { "set" } else { "removed" };
        self.record_integration_change(context, actor, "trakt", change, "client_id")?;
        Ok(settings)
    }

    /// Everybody manages their own Trakt account, and nobody else's.
    pub fn trakt_status(&self, actor: &ActorContext) -> Result<TraktStatus> {
        self.integrations.trakt().status(trakt_user(actor)?)
    }

    pub async fn start_trakt_link(&self, actor: &ActorContext) -> Result<TraktStatus> {
        self.integrations.trakt().start_link(trakt_user(actor)?).await
    }

    pub fn cancel_trakt_link(&self, actor: &ActorContext) -> Result<TraktStatus> {
        self.integrations.trakt().cancel_link(trakt_user(actor)?)
    }

    pub fn set_trakt_options(
        &self,
        actor: &ActorContext,
        options: TraktOptions,
    ) -> Result<TraktStatus> {
        self.integrations.trakt().set_options(trakt_user(actor)?, options)
    }

    pub fn sync_trakt_now(&self, actor: &ActorContext) -> Result<TraktStatus> {
        self.integrations.trakt().sync_now(trakt_user(actor)?)
    }

    pub async fn unlink_trakt(&self, actor: &ActorContext) -> Result<TraktStatus> {
        self.integrations.trakt().unlink(trakt_user(actor)?).await
    }

    pub(super) fn owner_changes(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        action: &str,
    ) -> Result<()> {
        self.ensure_authorized(context, actor, action, self.authz.can_manage_configuration(actor))?;
        self.ensure_owner(actor)
    }

    pub(super) fn record_integration_change(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        integration: &str,
        change: &str,
        id: &str,
    ) -> Result<()> {
        self.record_named_change(context, actor, integration, change, id, None)
    }

    /// `name` is what people call it, for things that may be gone when somebody reads the log.
    pub(super) fn record_named_change(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        integration: &str,
        change: &str,
        id: &str,
        name: Option<&str>,
    ) -> Result<()> {
        let mut summary = json!({ "integration": integration, "change": change });
        if let Some(name) = name {
            summary["name"] = json!(name);
        }
        let event = self.audit.record_event(
            context,
            INTEGRATION_CHANGED_TOPIC,
            &IntegrationChanged { integration: integration.to_string(), change: change.to_string() },
            AuditInsertRow {
                category: AuditCategory::Security,
                action: format!("{integration}_{change}"),
                outcome: AuditOutcome::Succeeded,
                origin: context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: integration.to_string(),
                    id: id.to_string(),
                }),
                target: None,
                summary_json: summary,
            },
        )?;
        self.event_bus
            .publish_committed(event)
            .map(drop)
            .map_err(|error| anyhow!(error.to_string()))
    }
}

fn trakt_user(actor: &ActorContext) -> Result<UserId> {
    let Some(user_id) = actor.user_id() else {
        bail!("Sign in to use Trakt.");
    };
    Ok(user_id)
}
