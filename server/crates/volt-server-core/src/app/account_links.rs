use anyhow::Result;
use uuid::Uuid;
use volt_model::identity::access::{GlobalEntitlement, Role};
use volt_model::identity::ids::UserId;
use volt_model::identity::session::SessionAuthenticationPayload;

use super::App;
use crate::audit::model::{ActionContext, AuditActorRef};
use crate::authz::model::ActorContext;
use crate::clients::model::{
    AutoApproval, ClientAuthorizationOutcome, ClientAuthorizationRequestCommand,
    ClientAuthorizationState,
};
use crate::identity::links::{
    AcceptInviteCommand, AccountLink, AccountLinkError, AccountLinkKind, AccountLinkPreview,
    CreateInviteCommand, CreatedAccountLink, InviteLibraries, MAX_INVITE_LIFETIME_HOURS,
    MAX_INVITE_USES, MAX_LINK_LABEL_CHARS, MAX_RESET_LIFETIME_HOURS,
};
use crate::identity::model::{AdminGuardError, DeviceRegistration, SignInCommand};
use crate::identity::service::NewAccountLink;

impl App {
    /// Creates a link that lets someone make their own standard account.
    pub fn create_invite_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: CreateInviteCommand,
    ) -> Result<CreatedAccountLink> {
        self.ensure_authorized(
            action_context,
            actor,
            "create_invite",
            self.authz.can_manage_users(actor),
        )?;
        if !(1..=MAX_INVITE_LIFETIME_HOURS).contains(&command.expires_in_hours) {
            return Err(AccountLinkError::InvalidExpiry.into());
        }
        if !(1..=MAX_INVITE_USES).contains(&command.max_uses) {
            return Err(AccountLinkError::InvalidUses.into());
        }
        self.ensure_libraries_shareable(actor, &command.libraries)?;
        let label = command
            .label
            .map(|label| {
                label
                    .trim()
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(MAX_LINK_LABEL_CHARS)
                    .collect::<String>()
            })
            .filter(|label| !label.is_empty());
        let commit = self.identity.create_account_link(
            action_context,
            AuditActorRef::from_actor(actor),
            NewAccountLink {
                kind: AccountLinkKind::Invite,
                label,
                user_id: None,
                libraries: command.libraries,
                max_uses: command.max_uses,
                lifetime_hours: command.expires_in_hours,
            },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    /// Creates a one-time link that lets `user_id` choose a new password.
    pub fn create_password_reset_link_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        expires_in_hours: u32,
    ) -> Result<CreatedAccountLink> {
        const ACTION: &str = "create_password_reset_link";
        self.ensure_authorized(
            action_context,
            actor,
            ACTION,
            self.authz.can_manage_users(actor),
        )?;
        if !(1..=MAX_RESET_LIFETIME_HOURS).contains(&expires_in_hours) {
            return Err(AccountLinkError::InvalidExpiry.into());
        }
        self.ensure_password_resettable(action_context, actor, ACTION, user_id)?;
        let target = self
            .identity
            .find_user(user_id)?
            .ok_or_else(|| anyhow::anyhow!("user not found"))?;
        if target.profile.disabled {
            return Err(AccountLinkError::AccountDisabled.into());
        }
        let commit = self.identity.create_account_link(
            action_context,
            AuditActorRef::from_actor(actor),
            NewAccountLink {
                kind: AccountLinkKind::PasswordReset,
                label: None,
                user_id: Some(user_id),
                libraries: InviteLibraries::Selected(Vec::new()),
                max_uses: 1,
                lifetime_hours: expires_in_hours,
            },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn account_links(&self, actor: &ActorContext) -> Result<Vec<AccountLink>> {
        self.authz.can_manage_users(actor)?;
        self.identity.account_links()
    }

    pub fn delete_account_link_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        link_id: Uuid,
    ) -> Result<bool> {
        self.ensure_authorized(
            action_context,
            actor,
            "delete_account_link",
            self.authz.can_manage_users(actor),
        )?;
        let commit = self.identity.delete_account_link(
            action_context,
            AuditActorRef::from_actor(actor),
            link_id,
        )?;
        if let Some(commit) = &commit {
            self.publish_action_commit(commit)?;
        }
        Ok(commit.is_some())
    }

    /// What the holder of a link sees before using it. Needs no account.
    pub fn account_link_preview(&self, token: &str) -> Result<Option<AccountLinkPreview>> {
        self.identity.account_link_preview(token)
    }

    /// Checks an invitation without using it, so a mistyped name does not approve
    /// the device or spend the link.
    pub fn validate_invite(&self, command: &AcceptInviteCommand) -> Result<()> {
        self.usable_link(&command.token, AccountLinkKind::Invite)?;
        self.identity.validate_invited_account(command)
    }

    /// Approves the device that holds a valid link: the administrator already
    /// trusted this person, so they should not have to approve the browser as well.
    /// A device the owner denied or revoked stays blocked.
    pub fn authorize_client_with_account_link(
        &self,
        action_context: &ActionContext,
        token: &str,
        command: ClientAuthorizationRequestCommand,
    ) -> Result<ClientAuthorizationOutcome> {
        if self.account_link_preview(token)?.is_none() {
            return Err(AccountLinkError::Unavailable.into());
        }
        if self
            .clients
            .find_by_device_id(command.client_device_id.trim())?
            .is_some_and(|client| {
                matches!(
                    client.state,
                    ClientAuthorizationState::Denied | ClientAuthorizationState::Revoked
                )
            })
        {
            return Err(AccountLinkError::DeviceBlocked.into());
        }
        let commit = self.clients.request_with_action(
            action_context,
            AuditActorRef::anonymous(command.request_is_remote),
            command,
            Some(AutoApproval::AccountLink),
        )?;
        self.publish_client_commit(&commit)?;
        Ok(commit.value)
    }

    /// Creates the invited account and signs it in on `device`.
    pub fn accept_invite_with_action(
        &self,
        action_context: &ActionContext,
        command: AcceptInviteCommand,
        device: DeviceRegistration,
        request_is_remote: bool,
    ) -> Result<SessionAuthenticationPayload> {
        let password = command.password.clone();
        let commit = self.identity.accept_invite(
            action_context,
            AuditActorRef::anonymous(request_is_remote),
            command,
        )?;
        self.publish_action_commit(&commit)?;
        self.sign_in_with_action(
            action_context,
            SignInCommand {
                username: commit.value.username,
                password,
                device,
                request_is_remote,
            },
        )
    }

    /// Checks a reset link and the new password without using the link, so a refused
    /// password does not approve the device.
    pub fn validate_password_reset(&self, token: &str, new_password: &str) -> Result<()> {
        self.usable_link(token, AccountLinkKind::PasswordReset)?;
        self.identity.validate_password_reset(token, new_password)
    }

    /// Sets a new password through a reset link and returns the username to sign in
    /// with. Two-factor codes and account PINs still apply at sign-in.
    pub fn reset_password_with_link(
        &self,
        action_context: &ActionContext,
        token: &str,
        new_password: &str,
        request_is_remote: bool,
    ) -> Result<String> {
        let commit = self.identity.reset_password_with_link(
            action_context,
            AuditActorRef::anonymous(request_is_remote),
            token,
            new_password,
        )?;
        self.publish_action_commit(&commit)?;
        // Failed guesses at the forgotten password must not lock out the new one.
        self.abuse_limits
            .sign_in
            .forget_account(&commit.value.username);
        Ok(commit.value.username)
    }

    /// Someone else's password can be reset by a user manager, except the owner's,
    /// and an administrator's only by another administrator.
    pub(super) fn ensure_password_resettable(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
        user_id: UserId,
    ) -> Result<()> {
        if actor.is_system {
            return Ok(());
        }
        if actor.user_id() == Some(user_id) {
            return Err(anyhow::anyhow!(
                "use changeMyPassword for the current user password flow"
            ));
        }
        let guard = if self.owner_user_id()? == Some(user_id) {
            Some(AdminGuardError::OwnerProtected)
        } else if !actor.is_admin()
            && self
                .identity
                .find_user(user_id)?
                .is_some_and(|target| target.profile.role == Role::Admin)
        {
            Some(AdminGuardError::AdminRequired)
        } else {
            None
        };
        match guard {
            Some(error) => Err(self.admin_guard_denied(
                action_context,
                actor,
                attempted_action,
                user_id,
                error,
            )),
            None => Ok(()),
        }
    }

    fn usable_link(&self, token: &str, kind: AccountLinkKind) -> Result<AccountLinkPreview> {
        self.account_link_preview(token)?
            .filter(|link| link.kind == kind)
            .ok_or_else(|| AccountLinkError::Unavailable.into())
    }

    fn ensure_libraries_shareable(
        &self,
        actor: &ActorContext,
        libraries: &InviteLibraries,
    ) -> Result<()> {
        match libraries {
            InviteLibraries::All => {
                if !actor.is_admin() && !actor.has_global(GlobalEntitlement::LibraryAdmin) {
                    return Err(AccountLinkError::LibraryNotAllowed.into());
                }
            }
            InviteLibraries::Selected(ids) if ids.is_empty() => {
                return Err(AccountLinkError::NoLibraries.into());
            }
            InviteLibraries::Selected(ids) => {
                let visible = self.browseable_library_ids(actor)?;
                if ids.iter().any(|id| !visible.contains(id)) {
                    return Err(AccountLinkError::LibraryNotAllowed.into());
                }
            }
        }
        Ok(())
    }
}
