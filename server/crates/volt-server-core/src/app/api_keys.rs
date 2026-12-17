use anyhow::Result;

use crate::api_keys::model::ApiKey;
use crate::authz::model::ActorContext;

use super::App;

impl App {
    pub fn api_keys(&self, actor: &ActorContext) -> Result<Vec<ApiKey>> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "api_keys",
            self.authz.can_manage_configuration(actor),
        )?;
        // Keys authenticate with server authority, so only the owner may see them.
        self.ensure_owner(actor)?;
        self.api_keys.list()
    }

    pub fn create_api_key(&self, actor: &ActorContext, app_name: &str) -> Result<ApiKey> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "create_api_key",
            self.authz.can_manage_configuration(actor),
        )?;
        self.ensure_owner(actor)?;
        self.api_keys.create(app_name)
    }

    pub fn delete_api_key(&self, actor: &ActorContext, access_token: &str) -> Result<()> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "delete_api_key",
            self.authz.can_manage_configuration(actor),
        )?;
        self.ensure_owner(actor)?;
        self.api_keys.delete(access_token)
    }

    pub fn authenticate_api_key(
        &self,
        access_token: &str,
        request_is_remote: bool,
    ) -> Result<Option<ActorContext>> {
        if self.api_keys.find_by_access_token(access_token)?.is_none() {
            return Ok(None);
        }
        let mut actor = ActorContext::system();
        actor.request_is_remote = request_is_remote;
        Ok(Some(actor))
    }
}
