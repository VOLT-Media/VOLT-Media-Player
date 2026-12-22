//! Two-step verification and account PINs: people manage their own, and whoever may
//! reset a password can turn two-step verification off for someone who is stuck.

use anyhow::{Result, anyhow};
use serde_json::json;
use volt_model::identity::ids::UserId;

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::identity::persistence::VerifiedAccount;
use crate::identity::profile::{PinChange, ProfileSettings};
use crate::identity::service::authenticator::Enrollment;
use crate::sign_in_guard::minutes;

impl App {
    /// Whether the signed-in account uses two-step verification.
    pub fn authenticator_enabled(&self, actor: &ActorContext) -> Result<bool> {
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to view two-step verification."))?;
        self.identity.authenticator_enabled(user_id)
    }

    /// Whether an account uses two-step verification, for itself or a user manager.
    pub fn account_authenticator_enabled(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<bool> {
        if actor.user_id() != Some(user_id) {
            self.authz
                .can_read_users(actor)
                .map_err(|error| anyhow!(error.to_string()))?;
        }
        self.identity.authenticator_enabled(user_id)
    }

    pub fn begin_authenticator(&self, actor: &ActorContext, password: &str) -> Result<Enrollment> {
        self.identity
            .begin_authenticator(self.confirm_own_password(actor, password)?)
    }

    pub fn confirm_authenticator(
        &self,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        self.confirm_authenticator_with_action(&self.system_action_context(), actor, password, code)
    }

    pub fn confirm_authenticator_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        let account = self.confirm_own_password(actor, password)?;
        let user_id = account.user_id;
        self.identity.confirm_authenticator(account, code)?;
        self.record_two_step_change(action, actor, user_id, "enable_authenticator")
    }

    pub fn disable_authenticator(
        &self,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        self.disable_authenticator_with_action(&self.system_action_context(), actor, password, code)
    }

    pub fn disable_authenticator_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        let account = self.confirm_own_password(actor, password)?;
        let user_id = account.user_id;
        self.identity.disable_authenticator(account, code)?;
        self.record_two_step_change(action, actor, user_id, "disable_authenticator")
    }

    /// Turns two-step verification off for someone who lost their authenticator and
    /// recovery codes. The same people who may reset the account's password may do this,
    /// so the owner's can only be reset from the command line on the server computer.
    /// Returns false when it was not on.
    pub fn reset_authenticator_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<bool> {
        if !actor.is_system {
            self.account_age_group(actor)?;
        }
        self.ensure_authorized(
            action,
            actor,
            "reset_authenticator",
            self.authz.can_manage_users(actor),
        )?;
        if actor.user_id() == Some(user_id) {
            return Err(anyhow!(
                "Turn off your own two-step verification with your password and a code."
            ));
        }
        self.ensure_password_resettable(action, actor, "reset_authenticator", user_id)?;
        if !self.identity.remove_authenticator(user_id)? {
            return Ok(false);
        }
        self.record_two_step_change(action, actor, user_id, "reset_authenticator")?;
        Ok(true)
    }

    /// Lets people set, change or remove the PIN on their own account. Age limits stay
    /// as an administrator left them.
    pub fn set_my_pin_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        password: &str,
        pin: PinChange,
    ) -> Result<ProfileSettings> {
        let user_id = self.confirm_own_password(actor, password)?.user_id;
        let age = self.identity.profile_settings(user_id)?.age_group;
        self.save_account_profile(action, actor, user_id, age, pin, None)
    }

    /// Asks for the password again before a sensitive change.
    pub(super) fn confirm_own_password(
        &self,
        actor: &ActorContext,
        password: &str,
    ) -> Result<VerifiedAccount> {
        self.account_age_group(actor)?;
        self.confirm_password_of(actor, password)
    }

    /// Checks the password of whoever is signed in. A stolen or borrowed session gets
    /// no more guesses at it than the sign-in page allows. Nobody else's wrong
    /// passwords count here.
    pub(super) fn confirm_password_of(
        &self,
        actor: &ActorContext,
        password: &str,
    ) -> Result<VerifiedAccount> {
        let account = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to manage your account."))?
            .to_string();
        let guesses = &self.abuse_limits.password_confirmations;
        guesses.count(account.clone(), String::new()).map_err(|wait| {
            anyhow!("Too many wrong passwords. Try again in {}.", minutes(&wait))
        })?;
        let verified = self.identity.verify_own_password(actor, password)?;
        guesses.clear(&account, "");
        Ok(verified)
    }

    fn record_two_step_change(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        change: &str,
    ) -> Result<()> {
        let event = self.audit.record_event(
            action,
            "identity.authenticator_changed",
            &json!({ "userId": user_id, "change": change }),
            AuditInsertRow {
                category: AuditCategory::Security,
                action: change.to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "user".into(),
                    id: user_id.to_string(),
                }),
                target: None,
                summary_json: json!({}),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(())
    }
}
