use anyhow::{Result, anyhow, ensure};
use serde_json::json;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::identity::session::SessionAuthenticationPayload;

use super::App;
use super::identity::classify_sign_in_error;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::identity::model::DeviceRegistration;
use crate::identity::profile::ProfileError;
use crate::identity::service::authenticator::FactorError;
use crate::identity::service::library_access::UserLibraryAccess;
use crate::single_sign_on::{
    ConnectedAccount, Finished, Identity, NewPeople, Provider, ProviderInput, Purpose,
    SingleSignOnError, Started, Usage,
};

const INTEGRATION: &str = "single_sign_on";

/// What the browser brought back from the provider, and what VOLT asked for on top.
pub struct SignOnReturn {
    pub state: String,
    pub code: String,
    pub issuer: Option<String>,
    /// The secret that only the browser that left has.
    pub browser: Option<String>,
    pub device: DeviceRegistration,
    pub pin: Option<String>,
    pub two_factor_code: Option<String>,
    pub request_is_remote: bool,
}

pub enum SignOnOutcome {
    SignedIn(Box<SessionAuthenticationPayload>),
    /// The account that was already signed in is now connected.
    Connected,
}

/// One person's own connection.
pub struct MySingleSignOn {
    pub provider: Option<Provider>,
    pub account: Option<ConnectedAccount>,
    pub has_password: bool,
}

/// The provider decides who can sign in, so only the owner chooses it.
impl App {
    pub fn single_sign_on_settings(
        &self,
        actor: &ActorContext,
    ) -> Result<Option<(Provider, Usage)>> {
        self.ensure_owner(actor)?;
        let Some(provider) = self.single_sign_on.provider()? else {
            return Ok(None);
        };
        Ok(Some((provider, self.single_sign_on.usage()?)))
    }

    pub async fn set_single_sign_on(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        input: ProviderInput,
    ) -> Result<()> {
        self.owner_changes(context, actor, "set_single_sign_on")?;
        let access = library_access(input.all_libraries, &input.library_ids);
        self.validate_library_selection(&access)?;
        ensure!(
            !input.enabled
                || input.new_people == NewPeople::Nobody
                || input.all_libraries
                || !input.library_ids.is_empty(),
            "Choose at least one library for people who join."
        );
        self.single_sign_on.save(input).await?;
        self.record_integration_change(context, actor, INTEGRATION, "updated", "provider")
    }

    /// Forgets the provider and every connection to it.
    pub fn remove_single_sign_on(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
    ) -> Result<()> {
        self.owner_changes(context, actor, "remove_single_sign_on")?;
        self.single_sign_on.remove()?;
        self.record_integration_change(context, actor, INTEGRATION, "removed", "provider")
    }

    /// The provider for the sign-in page. It is never contacted for this, so the page
    /// works the same when the provider is down.
    pub fn single_sign_on(&self) -> Result<Option<Provider>> {
        self.single_sign_on.active()
    }

    pub fn my_single_sign_on(&self, actor: &ActorContext) -> Result<MySingleSignOn> {
        self.account_age_group(actor)?;
        let user_id = signed_in(actor)?;
        Ok(MySingleSignOn {
            provider: self.single_sign_on.active()?,
            account: self.single_sign_on.connected_account(user_id)?,
            has_password: self.identity.has_password(user_id)?,
        })
    }

    /// Somebody's connection, for the people who look after accounts.
    pub fn user_single_sign_on(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<Option<ConnectedAccount>> {
        self.authz.can_read_users(actor)?;
        self.single_sign_on.connected_account(user_id)
    }

    /// Starts a sign-in for whoever uses this device. `device` only limits how often.
    pub async fn start_single_sign_on(
        &self,
        device: &str,
        address: &str,
        browser: Option<&str>,
    ) -> Result<Started> {
        self.ensure_single_sign_on_pace(device)?;
        self.single_sign_on.start(Purpose::SignIn, address, browser).await
    }

    /// Starts connecting the signed-in account. It becomes a second way in, so it takes
    /// the password, like every other change to how somebody signs in.
    pub async fn start_single_sign_on_connection(
        &self,
        actor: &ActorContext,
        password: &str,
        device: &str,
        address: &str,
        browser: Option<&str>,
    ) -> Result<Started> {
        let account = self.confirm_own_password(actor, password)?;
        self.ensure_single_sign_on_pace(device)?;
        if self.single_sign_on.connected_account(account.user_id)?.is_some() {
            return Err(SingleSignOnError::AlreadyConnected.into());
        }
        let purpose = Purpose::Connect {
            user_id: account.user_id,
            session_id: account.session_id,
        };
        self.single_sign_on.start(purpose, address, browser).await
    }

    pub async fn finish_single_sign_on(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        returned: SignOnReturn,
    ) -> Result<SignOnOutcome> {
        let finished = self
            .single_sign_on
            .finish(
                &returned.state,
                returned.browser.as_deref(),
                &returned.code,
                returned.issuer.as_deref(),
            )
            .await?;
        if let Purpose::Connect { user_id, session_id } = finished.purpose {
            // Somebody else may have signed in here while the browser was away.
            if actor.user_id() != Some(user_id) || actor.session_id() != Some(session_id) {
                return Err(SingleSignOnError::Expired.into());
            }
            self.account_age_group(actor)?;
            self.single_sign_on.connect(&finished, user_id)?;
            self.record_connection_change(context, actor, user_id, "connect_single_sign_on")?;
            return Ok(SignOnOutcome::Connected);
        }
        let user_id = match self.single_sign_on.user_of(&finished.identity)? {
            Some(user_id) => user_id,
            None => self.join_with_single_sign_on(context, &finished, returned.request_is_remote)?,
        };
        let signed_in = self.identity.sign_in_with_single_sign_on(
            context,
            user_id,
            returned.device,
            returned.request_is_remote,
            returned.pin.as_deref(),
            returned.two_factor_code,
        );
        match signed_in {
            Ok(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(SignOnOutcome::SignedIn(Box::new(
                    self.identity.session_authentication_payload(commit.value),
                )))
            }
            Err(error) => {
                if let Some(reason) = classify_sign_in_error(&error) {
                    self.record_single_sign_on_failure(context, &finished.identity, reason)?;
                }
                // The PIN and two-step rules count wrong answers and lock by themselves.
                if error.is::<ProfileError>() || error.is::<FactorError>() {
                    self.single_sign_on.keep(&returned.state, finished);
                }
                Err(error)
            }
        }
    }

    /// Takes the provider away from the signed-in account. Its password remains, and
    /// having to enter it here makes sure that there is one.
    pub fn disconnect_my_single_sign_on(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        password: &str,
    ) -> Result<bool> {
        let user_id = self.confirm_own_password(actor, password)?.user_id;
        self.disconnect_and_record(context, actor, user_id)
    }

    /// The same people who may reset somebody's password may disconnect them. Without a
    /// password they then need a reset link to get back in.
    pub fn disconnect_user_single_sign_on(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<bool> {
        const ACTION: &str = "disconnect_single_sign_on";
        if !actor.is_system {
            self.account_age_group(actor)?;
        }
        self.ensure_authorized(context, actor, ACTION, self.authz.can_manage_users(actor))?;
        self.ensure_password_resettable(context, actor, ACTION, user_id)?;
        self.disconnect_and_record(context, actor, user_id)
    }

    fn disconnect_and_record(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<bool> {
        if !self.single_sign_on.disconnect(user_id)? {
            return Ok(false);
        }
        self.record_connection_change(context, actor, user_id, "disconnect_single_sign_on")?;
        Ok(true)
    }

    fn join_with_single_sign_on(
        &self,
        context: &ActionContext,
        finished: &Finished,
        request_is_remote: bool,
    ) -> Result<UserId> {
        let provider = &finished.provider;
        if let Err(refusal) = provider.welcomes(&finished.identity) {
            self.record_single_sign_on_failure(context, &finished.identity, "not_connected")?;
            return Err(refusal.into());
        }
        let commit = self.identity.join_with_single_sign_on(
            context,
            AuditActorRef::anonymous(request_is_remote),
            &provider.name,
            &finished.identity,
            library_access(provider.all_libraries, &provider.library_ids),
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value.id)
    }

    fn ensure_single_sign_on_pace(&self, device: &str) -> Result<()> {
        ensure!(
            self.abuse_limits.single_sign_on_starts.allow(device),
            "Too many sign-in attempts. Try again in a minute."
        );
        Ok(())
    }

    fn record_single_sign_on_failure(
        &self,
        context: &ActionContext,
        identity: &Identity,
        reason: &str,
    ) -> Result<()> {
        if self.abuse_limits.recorded_sign_in_failures.allow("all") {
            let event = self.identity.record_sign_in_failed(context, &identity.label(), reason)?;
            self.event_bus.publish_committed(event)?;
        }
        Ok(())
    }

    fn record_connection_change(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        change: &str,
    ) -> Result<()> {
        let event = self.audit.record_event(
            context,
            "identity.single_sign_on_changed",
            &json!({ "userId": user_id, "change": change }),
            AuditInsertRow {
                category: AuditCategory::Security,
                action: change.to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "user".to_string(),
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

fn signed_in(actor: &ActorContext) -> Result<UserId> {
    actor.user_id().ok_or_else(|| anyhow!("Sign in to manage your account."))
}

fn library_access(all: bool, ids: &[String]) -> UserLibraryAccess {
    if all {
        UserLibraryAccess::All
    } else {
        UserLibraryAccess::selected(ids.iter().filter_map(|id| id.parse::<LibraryId>().ok()))
    }
}
