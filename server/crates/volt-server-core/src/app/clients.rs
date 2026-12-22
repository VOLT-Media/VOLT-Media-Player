use anyhow::{Result, bail};
use serde_json::Value;
use uuid::Uuid;
use volt_model::identity::session::SessionAuthenticationPayload;

use crate::audit::model::{ActionContext, AuditActorRef};
use crate::authz::model::{ActorContext, AuthorizationError};
use crate::clients::model::{
    AuthorizedClient, AutoApproval, ClientAuthorizationOutcome,
    ClientAuthorizationRequestCommand, ClientAuthorizationState, ClientSelector,
    DEFAULT_SERVER_NAME, SERVER_VERSION, ServerAccessPolicy, ServerAccessPolicyUpdate,
    ServerIdentity,
};
use crate::clients::service::{ClientCommit, ClientDecision};
use crate::identity::model::{AccountValidationError, CreateAccountCommand, SignInCommand};

use super::App;

/// Pending pairing requests the server keeps before refusing new devices.
const MAX_PENDING_CLIENTS: usize = 200;

impl App {
    pub fn server_access_policy(&self) -> Result<ServerAccessPolicy> {
        self.clients.policy()
    }

    /// Server identity for approved clients: id, display name and version.
    pub fn server_identity(&self) -> Result<ServerIdentity> {
        let name = self
            .configuration
            .override_value("system")?
            .as_ref()
            .and_then(|value| value.get("ServerName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(DEFAULT_SERVER_NAME)
            .to_string();
        Ok(ServerIdentity {
            id: self.installation_id()?,
            name,
            version: SERVER_VERSION.to_string(),
            owner_setup_required: self.identity.owner_bootstrap_allowed()?,
            account_creation_allowed: self.clients.policy()?.account_creation_allowed,
        })
    }

    pub fn server_access_policy_for_actor(&self, actor: &ActorContext) -> Result<ServerAccessPolicy> {
        self.authorize_client_admin(
            &self.system_action_context(),
            actor,
            "read_server_access_policy",
        )?;
        self.clients.policy()
    }

    /// Owner-only: toggles self-service account creation and loopback trust.
    ///
    /// Withdrawing loopback trust also revokes the clients that trust let in, so
    /// devices on this computer must be approved again. `keep_client_id` (the client
    /// making the change) is spared so the owner is not locked out of the admin UI.
    pub fn set_server_access_policy_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        update: ServerAccessPolicyUpdate,
        keep_client_id: Option<Uuid>,
    ) -> Result<ServerAccessPolicy> {
        let permitted = self
            .authz
            .can_manage_configuration(actor)
            .and_then(|()| {
                if actor.is_admin() {
                    Ok(())
                } else {
                    Err(AuthorizationError::Forbidden)
                }
            });
        self.authorize_typed(action_context, actor, "set_server_access_policy", permitted)?;
        self.ensure_owner(actor)?;
        let trusted_before = self.clients.policy()?.trust_loopback_clients;
        let commit = self.clients.set_policy_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            update,
        )?;
        self.publish_client_commit(&commit)?;
        if trusted_before && !commit.value.trust_loopback_clients {
            self.revoke_automatic_loopback_clients(action_context, actor, keep_client_id)?;
        }
        Ok(commit.value)
    }

    /// Revokes approved clients that were let in automatically (no deciding user)
    /// from a loopback address.
    fn revoke_automatic_loopback_clients(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        keep_client_id: Option<Uuid>,
    ) -> Result<()> {
        let automatic_loopback = self
            .clients
            .list(Some(ClientAuthorizationState::Approved))?
            .into_iter()
            .filter(|client| client.decided_by.is_none() && Some(client.id) != keep_client_id)
            .filter(|client| {
                client
                    .remote_address
                    .as_deref()
                    .and_then(|address| address.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|address| address.is_loopback())
            });
        for client in automatic_loopback {
            self.decide_client(
                action_context,
                actor,
                ClientSelector::Id(client.id),
                ClientDecision::Revoke,
            )?;
        }
        Ok(())
    }

    /// Records a client authorization request, auto-approving it on first run or
    /// for trusted loopback requests.
    pub fn request_client_authorization_with_action(
        &self,
        action_context: &ActionContext,
        command: ClientAuthorizationRequestCommand,
    ) -> Result<ClientAuthorizationOutcome> {
        // Anyone on the network can ask to pair, so bound how many new pending
        // clients one address, and the server as a whole, can create.
        if !command.request_is_local
            && self
                .clients
                .find_by_device_id(command.client_device_id.trim())?
                .is_none()
        {
            let address = command.remote_address.as_deref().unwrap_or("unknown");
            if !self.abuse_limits.pairing_requests.allow(address) {
                bail!("Too many pairing requests. Try again in a minute.");
            }
            let pending = self.clients.list(Some(ClientAuthorizationState::Pending))?.len();
            if pending >= MAX_PENDING_CLIENTS {
                bail!("Too many devices are waiting for approval. Approve or deny some first.");
            }
        }
        let auto_approval = self.client_auto_approval(&command)?;
        let commit = self.clients.request_with_action(
            action_context,
            AuditActorRef::anonymous(command.request_is_remote),
            command,
            auto_approval,
        )?;
        self.publish_client_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn client_authorization_status(
        &self,
        client_device_id: &str,
    ) -> Result<ClientAuthorizationOutcome> {
        self.clients.status(client_device_id)
    }

    /// Resolves a presented client token, whatever the client's state.
    pub fn client_for_token(&self, token: &str) -> Result<Option<AuthorizedClient>> {
        self.clients.find_by_token(token)
    }

    /// Resolves a client token and returns it only when the client is approved.
    pub fn authorized_client_for_token(&self, token: &str) -> Result<Option<AuthorizedClient>> {
        Ok(self
            .clients
            .find_by_token(token)?
            .filter(|client| client.state == ClientAuthorizationState::Approved))
    }

    pub fn client_for_device_id(&self, client_device_id: &str) -> Result<Option<AuthorizedClient>> {
        self.clients.find_by_device_id(client_device_id)
    }

    pub fn authorized_clients(
        &self,
        actor: &ActorContext,
        state: Option<ClientAuthorizationState>,
    ) -> Result<Vec<AuthorizedClient>> {
        self.authorize_client_admin(&self.system_action_context(), actor, "list_clients")?;
        self.clients.list(state)
    }

    pub fn authorized_client(
        &self,
        actor: &ActorContext,
        selector: &ClientSelector,
    ) -> Result<Option<AuthorizedClient>> {
        self.authorize_client_admin(&self.system_action_context(), actor, "read_client")?;
        self.clients.find(selector)
    }

    pub fn approve_client_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        selector: ClientSelector,
    ) -> Result<AuthorizedClient> {
        self.decide_client(action_context, actor, selector, ClientDecision::Approve)
    }

    pub fn deny_client_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        selector: ClientSelector,
    ) -> Result<AuthorizedClient> {
        self.decide_client(action_context, actor, selector, ClientDecision::Deny)
    }

    /// Revokes an approved client and ends every session opened from it.
    pub fn revoke_client_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        selector: ClientSelector,
    ) -> Result<AuthorizedClient> {
        self.decide_client(action_context, actor, selector, ClientDecision::Revoke)
    }

    /// Self-service account creation, available only when the owner allows it.
    /// Creates a default (non-admin) account and signs it in on the given device.
    pub fn create_account_with_action(
        &self,
        action_context: &ActionContext,
        command: CreateAccountCommand,
    ) -> Result<SessionAuthenticationPayload> {
        if !self.clients.policy()?.account_creation_allowed
            || self.identity.owner_bootstrap_allowed()?
        {
            return Err(AccountValidationError::AccountCreationDisabled.into());
        }
        let commit = self.identity.create_account_with_action(
            action_context,
            AuditActorRef::anonymous(command.request_is_remote),
            &command.username,
            &command.display_name,
            &command.password,
        )?;
        self.publish_action_commit(&commit)?;
        self.share_all_libraries_with_new_user(action_context, commit.value.id)?;
        self.sign_in_with_action(
            action_context,
            SignInCommand {
                username: commit.value.username,
                password: command.password,
                device: command.device,
                request_is_remote: command.request_is_remote,
            },
        )
    }

    fn decide_client(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        selector: ClientSelector,
        decision: ClientDecision,
    ) -> Result<AuthorizedClient> {
        let attempted = match decision {
            ClientDecision::Approve => "approve_client",
            ClientDecision::Deny => "deny_client",
            ClientDecision::Revoke => "revoke_client",
        };
        self.authorize_client_admin(action_context, actor, attempted)?;
        let commit = self.clients.decide_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            selector,
            decision,
        )?;
        self.publish_client_commit(&commit)?;
        Ok(commit.value)
    }

    fn client_auto_approval(
        &self,
        command: &ClientAuthorizationRequestCommand,
    ) -> Result<Option<AutoApproval>> {
        if !command.request_is_local {
            return Ok(None);
        }
        if !command.request_is_remote && self.identity.owner_bootstrap_allowed()? {
            return Ok(Some(AutoApproval::FirstRun));
        }
        if self.clients.policy()?.trust_loopback_clients {
            return Ok(Some(AutoApproval::TrustedLoopback));
        }
        Ok(None)
    }

    fn authorize_client_admin(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
    ) -> Result<()> {
        let permitted = self.authz.can_manage_users(actor);
        self.authorize_typed(action_context, actor, attempted_action, permitted)
    }

    /// Like `ensure_authorized`, but keeps the typed error so the API can report a
    /// stable error code.
    fn authorize_typed(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
        result: std::result::Result<(), AuthorizationError>,
    ) -> Result<()> {
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.ensure_authorized(
                    action_context,
                    actor,
                    attempted_action,
                    Err(error.clone()),
                );
                Err(error.into())
            }
        }
    }

    pub(super) fn publish_client_commit<T>(&self, commit: &ClientCommit<T>) -> Result<()> {
        for event in &commit.events {
            self.event_bus.publish_committed(event.clone())?;
        }
        Ok(())
    }
}
