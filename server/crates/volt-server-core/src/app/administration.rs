//! Owner and administrator tasks behind the server settings pages: who can watch
//! what, the server's name, links to other VOLT servers, and play statistics.

use std::collections::BTreeSet;

use anyhow::{Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;
use volt_model::identity::ids::{LibraryId, PlaybackSessionId, UserId};
use volt_model::identity::user::UserAccount;
use volt_model::playback::PLAYBACK_ENDED_TOPIC;
use volt_model::playback::session::{PlaybackEnded, PlaybackSession};

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
    AuditTargetRef,
};
use crate::authz::model::ActorContext;
use crate::identity::service::library_access::UserLibraryAccess;
use crate::operations::model::PlayStatistics;

pub(super) const SERVER_LINKS_SECTION: &str = "volt-server-links";
const MAX_SERVER_LINKS: usize = 50;
const MAX_NAME_CHARS: usize = 64;
const MAX_STOP_MESSAGE_CHARS: usize = 200;

/// A stream an administrator ended, and what its viewer is told.
#[derive(Debug, Clone)]
pub struct StoppedPlayback {
    pub session: PlaybackSession,
    pub reason: String,
}

/// Another VOLT server this server's administrators can switch to. Only a name and
/// an address are kept; signing in happens on that server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLink {
    pub name: String,
    pub url: String,
}

impl App {
    pub fn user_library_access(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<UserLibraryAccess> {
        self.authz
            .can_read_users(actor)
            .or_else(|_| self.authz.can_manage_users(actor))
            .map_err(|error| anyhow!(error.to_string()))?;
        self.effective_library_access(user_id)
    }

    fn effective_library_access(&self, user_id: UserId) -> Result<UserLibraryAccess> {
        let Some(user) = self.identity.find_user(user_id)? else {
            bail!("That account no longer exists.");
        };
        self.account_library_access(&user)
    }

    /// The libraries of an account the caller may already see.
    pub fn account_library_access(&self, account: &UserAccount) -> Result<UserLibraryAccess> {
        if account.profile.role == volt_model::identity::access::Role::Admin {
            return Ok(UserLibraryAccess::All);
        }
        self.identity.library_access(account.profile.id)
    }

    /// Confirms every id names a library on this server.
    pub fn validate_library_selection(&self, access: &UserLibraryAccess) -> Result<()> {
        let UserLibraryAccess::Selected(ids) = access else {
            return Ok(());
        };
        let known: BTreeSet<String> = self
            .library
            .root_ids()?
            .iter()
            .map(LibraryId::to_string)
            .collect();
        ensure!(
            ids.is_subset(&known),
            "One of those libraries no longer exists. Refresh and choose again."
        );
        Ok(())
    }

    pub fn set_user_library_access_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        access: UserLibraryAccess,
    ) -> Result<UserLibraryAccess> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_library_access",
            self.authz.can_manage_users(actor),
        )?;
        let Some(target) = self.identity.find_user(user_id)? else {
            bail!("That account no longer exists.");
        };
        ensure!(
            target.profile.role != volt_model::identity::access::Role::Admin,
            "Administrators can always watch every library."
        );
        self.validate_library_selection(&access)?;
        let commit = self.identity.set_library_access_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            access,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn share_all_libraries(&self, actor: &ActorContext, user_id: UserId) -> Result<()> {
        self.set_user_library_access_with_action(
            &self.system_action_context(),
            actor,
            user_id,
            UserLibraryAccess::All,
        )
        .map(|_| ())
    }

    /// Accounts made without an explicit choice can watch everything, so that a new
    /// person never signs in to an empty server.
    pub(crate) fn share_all_libraries_with_new_user(
        &self,
        action_context: &ActionContext,
        user_id: UserId,
    ) -> Result<()> {
        let commit = self.identity.set_library_access_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            user_id,
            UserLibraryAccess::All,
        )?;
        self.publish_action_commit(&commit)
    }

    pub fn set_server_name(&self, actor: &ActorContext, name: &str) -> Result<()> {
        let name = clean_name(name, "server name")?;
        let mut system = match self.configuration.override_value("system")? {
            Some(Value::Object(system)) => system,
            _ => serde_json::Map::new(),
        };
        system.insert("ServerName".to_string(), json!(name));
        self.save_configuration_override(actor, "system", Value::Object(system))?;
        Ok(())
    }

    pub fn server_links(&self, actor: &ActorContext) -> Result<Vec<ServerLink>> {
        self.authz
            .can_manage_configuration(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self
            .configuration
            .override_value(SERVER_LINKS_SECTION)?
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default())
    }

    /// Replaces the list, keeping the order given.
    pub fn save_server_links(
        &self,
        actor: &ActorContext,
        links: Vec<ServerLink>,
    ) -> Result<Vec<ServerLink>> {
        ensure!(
            links.len() <= MAX_SERVER_LINKS,
            "You can save up to {MAX_SERVER_LINKS} servers."
        );
        let mut seen = BTreeSet::new();
        let mut saved = Vec::with_capacity(links.len());
        for link in links {
            let link = ServerLink {
                name: clean_name(&link.name, "server name")?,
                url: normalize_server_url(&link.url)?,
            };
            ensure!(
                seen.insert(link.url.clone()),
                "{} is already in your list.",
                link.url
            );
            saved.push(link);
        }
        self.save_configuration_override(actor, SERVER_LINKS_SECTION, serde_json::to_value(&saved)?)?;
        Ok(saved)
    }

    /// Stops another person's stream and tells them why.
    pub fn stop_stream_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        message: Option<&str>,
    ) -> Result<StoppedPlayback> {
        self.ensure_authorized(
            action_context,
            actor,
            "stop_stream",
            self.authz.can_manage_operations(actor),
        )?;
        let message = message.map(str::trim).filter(|message| !message.is_empty());
        ensure!(
            message.is_none_or(|message| message.chars().count() <= MAX_STOP_MESSAGE_CHARS
                && !message.chars().any(char::is_control)),
            "Use a message of up to {MAX_STOP_MESSAGE_CHARS} characters on one line."
        );
        let reason = match message {
            Some(message) => format!("Stopped by the server administrator: {message}"),
            None => "Stopped by the server administrator.".to_string(),
        };
        let session = self
            .playback
            .stop_playback_session(playback_session_id, reason.clone())?;
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_ENDED_TOPIC,
            &PlaybackEnded {
                playback_session_id: session.id,
                position_ms: session.position_ms,
            },
            AuditInsertRow {
                category: AuditCategory::Operations,
                action: "stop_stream".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "playback_session".to_string(),
                    id: session.id.to_string(),
                }),
                target: Some(AuditTargetRef {
                    kind: "user".to_string(),
                    id: session.user_id.to_string(),
                }),
                summary_json: json!({ "message": message }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(StoppedPlayback { session, reason })
    }

    pub fn play_statistics(
        &self,
        actor: &ActorContext,
        days: u32,
        utc_offset_minutes: i32,
    ) -> Result<PlayStatistics> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.operations.play_statistics(days, utc_offset_minutes)
    }
}

fn clean_name(value: &str, label: &str) -> Result<String> {
    let value = value.trim();
    ensure!(!value.is_empty(), "Enter a {label}.");
    ensure!(
        value.chars().count() <= MAX_NAME_CHARS && !value.chars().any(char::is_control),
        "Use a {label} of up to {MAX_NAME_CHARS} characters."
    );
    Ok(value.to_string())
}

/// Accepts what people type ("192.168.1.20:7070", "https://media.example.com/player")
/// and keeps only the origin. Credentials in the address are refused.
fn normalize_server_url(value: &str) -> Result<String> {
    let value = value.trim();
    ensure!(!value.is_empty(), "Enter the server's address.");
    let candidate = if value.contains("://") {
        value.to_string()
    } else {
        format!("http://{value}")
    };
    let url = Url::parse(&candidate)
        .map_err(|_| anyhow!("{value} is not a valid server address."))?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Server addresses start with http:// or https://."
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Leave usernames and passwords out of the server address."
    );
    ensure!(url.host_str().is_some(), "{value} is not a valid server address.");
    Ok(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_addresses_are_reduced_to_a_safe_origin() {
        for (input, expected) in [
            ("192.168.1.20:7070", "http://192.168.1.20:7070"),
            (" https://media.example.com/player/?x=1#y ", "https://media.example.com"),
            ("http://[fd00::1]:7070/", "http://[fd00::1]:7070"),
            ("nas.local", "http://nas.local"),
        ] {
            assert_eq!(normalize_server_url(input).unwrap(), expected);
        }
        for input in ["", "javascript://alert(1)", "ftp://nas", "http://me:pw@nas", "http://"] {
            assert!(normalize_server_url(input).is_err(), "{input} should be refused");
        }
    }
}
