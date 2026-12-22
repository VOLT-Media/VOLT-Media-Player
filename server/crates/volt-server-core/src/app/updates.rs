use anyhow::{Result, anyhow};

use crate::authz::model::ActorContext;
use crate::updates::UpdateStatus;

use super::App;

impl App {
    pub fn update_status(&self, actor: &ActorContext) -> Result<UpdateStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.updates.status()
    }

    pub async fn check_for_updates(&self, actor: &ActorContext) -> Result<UpdateStatus> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "check_for_updates",
            self.authz.can_manage_configuration(actor),
        )?;
        self.updates.check_now().await
    }

    pub fn set_update_checks_enabled(
        &self,
        actor: &ActorContext,
        enabled: bool,
    ) -> Result<UpdateStatus> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "set_update_checks_enabled",
            self.authz.can_manage_configuration(actor),
        )?;
        self.updates.set_checks_enabled(enabled)
    }

    /// For the Jellyfin-compatible system info, which has already checked access.
    pub fn has_update_available(&self) -> bool {
        self.updates
            .status()
            .is_ok_and(|status| status.available.is_some())
    }
}
