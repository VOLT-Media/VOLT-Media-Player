//! Installing and using plugins. Installing belongs to the owner alone, because a plugin can
//! contact other computers and read what is in the libraries.

use anyhow::{Context, Result};
use serde_json::Value;
use volt_plugin_api::view::{ActionResult, View};

use super::App;
use crate::audit::model::ActionContext;
use crate::authz::model::ActorContext;
use crate::plugins::installed::Person;
use crate::plugins::model::{InstalledPlugin, OfferedPlugin, OpenablePage, PageVisit};

impl App {
    pub fn installed_plugins(&self, actor: &ActorContext) -> Result<Vec<InstalledPlugin>> {
        self.ensure_owner(actor)?;
        Ok(self.plugin_runtime.list())
    }

    /// Says what is in a zip, so that the owner can decide.
    pub fn inspect_plugin(&self, actor: &ActorContext, zip: &[u8]) -> Result<OfferedPlugin> {
        self.ensure_owner(actor)?;
        self.plugin_runtime.inspect(zip)
    }

    pub fn install_plugin(&self, context: &ActionContext, actor: &ActorContext, zip: &[u8]) -> Result<String> {
        self.owner_changes(context, actor, "install_plugin")?;
        let (id, replaced) = self.plugin_runtime.install(zip)?;
        let change = if replaced { "updated" } else { "installed" };
        self.record_plugin_change(context, actor, change, &id)?;
        Ok(id)
    }

    pub fn set_plugin_enabled(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        enabled: bool,
    ) -> Result<()> {
        self.owner_changes(context, actor, "switch_plugin")?;
        self.plugin_runtime.set_enabled(id, enabled)?;
        let change = if enabled { "turned_on" } else { "turned_off" };
        self.record_plugin_change(context, actor, change, id)
    }

    pub fn remove_plugin(&self, context: &ActionContext, actor: &ActorContext, id: &str) -> Result<()> {
        self.owner_changes(context, actor, "remove_plugin")?;
        let name = self.plugin_runtime.name(id);
        self.plugin_runtime.remove(id)?;
        self.record_named_change(context, actor, "plugin", "removed", id, name.as_deref())
    }

    fn record_plugin_change(&self, context: &ActionContext, actor: &ActorContext, change: &str, id: &str) -> Result<()> {
        let name = self.plugin_runtime.name(id);
        self.record_named_change(context, actor, "plugin", change, id, name.as_deref())
    }

    /// The plugin pages this person can open.
    pub fn plugin_pages(&self, actor: &ActorContext, visit: &PageVisit) -> Result<Vec<OpenablePage>> {
        if actor.user_id().is_none() {
            return Ok(Vec::new());
        }
        Ok(self.plugin_runtime.pages(&visit.language, self.actor_is_owner(actor)? && !visit.television))
    }

    pub fn open_plugin_page(
        &self,
        actor: &ActorContext,
        visit: &PageVisit,
        plugin: &str,
        page: &str,
        query: &Value,
    ) -> Result<View> {
        self.plugin_runtime.open_page(plugin, page, query, &self.plugin_person(actor, visit)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_plugin_action(
        &self,
        actor: &ActorContext,
        visit: &PageVisit,
        plugin: &str,
        page: &str,
        action: &str,
        values: &Value,
        query: &Value,
    ) -> Result<ActionResult> {
        let person = self.plugin_person(actor, visit)?;
        self.plugin_runtime.act(plugin, page, action, values, query, &person)
    }

    fn plugin_person(&self, actor: &ActorContext, visit: &PageVisit) -> Result<Person> {
        let signed_out = "Sign in to use this.";
        let user = actor.user_id().context(signed_out)?;
        let account = self.identity.find_user(user)?.context(signed_out)?;
        Ok(Person {
            id: user.to_string(),
            name: account.profile.display_name,
            is_owner: self.actor_is_owner(actor)?,
            at_television: visit.television,
            language: visit.language.chars().take(20).collect(),
            rule: self.account_age_group(actor)?,
        })
    }
}
