use anyhow::{Result, anyhow};
use serde_json::json;
use volt_model::operations::{REMOTE_ACCESS_CHANGED_TOPIC, RemoteAccessChanged};

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::remote_access::RemoteAccessService;
use crate::remote_access::model::{RemoteAccessRequest, RemoteAccessStatus};

impl App {
    /// For the web server that owns the HTTPS port. People go through the methods below.
    pub fn remote_access_service(&self) -> &RemoteAccessService {
        &self.remote_access
    }

    pub fn remote_access_status(&self, actor: &ActorContext) -> Result<RemoteAccessStatus> {
        self.ensure_owner(actor)?;
        Ok(self.remote_access.status())
    }

    pub fn test_remote_access(&self, actor: &ActorContext) -> Result<RemoteAccessStatus> {
        self.ensure_owner(actor)?;
        self.remote_access.test()?;
        Ok(self.remote_access.status())
    }

    /// Opening the home to the internet is the owner's decision alone.
    pub fn configure_remote_access(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        request: RemoteAccessRequest,
    ) -> Result<RemoteAccessStatus> {
        self.ensure_authorized(
            action_context,
            actor,
            "configure_remote_access",
            self.authz.can_manage_configuration(actor),
        )?;
        self.ensure_owner(actor)?;
        self.remote_access
            .configure(request)
            .map_err(|error| anyhow!(error.to_string()))?;
        let status = self.remote_access.status();
        let mode = serde_json::to_value(status.mode)?
            .as_str()
            .unwrap_or_default()
            .to_string();
        let event = self.audit.record_event(
            action_context,
            REMOTE_ACCESS_CHANGED_TOPIC,
            &RemoteAccessChanged { mode: mode.clone() },
            AuditInsertRow {
                category: AuditCategory::Security,
                action: "configure_remote_access".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "server".to_string(),
                    id: "remote_access".to_string(),
                }),
                target: None,
                summary_json: json!({ "mode": mode }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(status)
    }
}
