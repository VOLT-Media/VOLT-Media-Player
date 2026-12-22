use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use volt_model::devices::capability::DeviceClientCapabilities;
use volt_model::devices::device::DeviceProfile;
use volt_model::devices::events::{
    DEVICE_CAPABILITIES_UPDATED_TOPIC, DEVICE_CUSTOM_NAME_UPDATED_TOPIC, DEVICE_DELETED_TOPIC,
    DEVICE_RENAMED_TOPIC,
};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::{AssignableRole, GlobalEntitlement};
use volt_model::identity::auth::AuthProvider;
use volt_model::identity::events::{
    SESSION_REFRESHED_TOPIC, SESSION_REVOKED_TOPIC, SESSION_STARTED_TOPIC,
    USER_SESSIONS_REVOKED_TOPIC,
};
use volt_model::identity::ids::{DeviceId, SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{SessionAuthenticationPayload, SessionSummary};
use volt_model::identity::user::{UserAccount, UserProfile};

use serde_json::json;
use volt_model::audit::{AUTHORIZATION_DENIED_TOPIC, AuthorizationDenied};
use volt_model::identity::access::Role;

use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::identity::model::{
    AdminGuardError, ChangeMyPasswordCommand, CreateUserCommand, DeleteUserCommand,
    IdentityAuthError, RefreshSessionCommand,
    SetUserDisabledCommand, SetUserPasswordCommand, SetUserPolicyCommand, SetUserRoleCommand,
    SignInCommand, UpdateUserDisplayNameCommand, UpdateUserNameCommand,
};

use super::{App, MAX_EVENT_HISTORY_LIMIT};

const DEVICE_EVENT_TOPICS: [&str; 4] = [
    DEVICE_RENAMED_TOPIC,
    DEVICE_CUSTOM_NAME_UPDATED_TOPIC,
    DEVICE_CAPABILITIES_UPDATED_TOPIC,
    DEVICE_DELETED_TOPIC,
];

const SESSION_EVENT_TOPICS: [&str; 4] = [
    SESSION_STARTED_TOPIC,
    SESSION_REFRESHED_TOPIC,
    SESSION_REVOKED_TOPIC,
    USER_SESSIONS_REVOKED_TOPIC,
];

#[derive(Debug)]
pub struct UserProfileImageAsset {
    pub contents: Vec<u8>,
    pub content_type: &'static str,
}

impl App {
    pub fn system_actor(&self) -> ActorContext {
        self.identity.system_actor()
    }

    pub fn anonymous_actor(&self, request_is_remote: bool) -> ActorContext {
        self.identity.anonymous_actor(request_is_remote)
    }

    pub fn authenticate_access_token(
        &self,
        token: &str,
        request_is_remote: bool,
    ) -> Result<ActorContext> {
        self.identity
            .authenticate_access_token(token, request_is_remote)
    }

    pub fn auth_providers(&self) -> Vec<AuthProvider> {
        self.identity.auth_providers()
    }

    pub fn owner_bootstrap_allowed(&self) -> Result<bool> {
        self.identity.owner_bootstrap_allowed()
    }

    pub fn sign_in(&self, command: SignInCommand) -> Result<SessionAuthenticationPayload> {
        let action_context = self.system_action_context();
        self.sign_in_with_action(&action_context, command)
    }

    pub fn sign_in_with_action(
        &self,
        action_context: &ActionContext,
        command: SignInCommand,
    ) -> Result<SessionAuthenticationPayload> {
        self.sign_in_with_pin_with_action(action_context,command,None)
    }
    pub fn sign_in_with_pin_with_action(&self, action_context: &ActionContext, command: SignInCommand, pin: Option<&str>) -> Result<SessionAuthenticationPayload> {
        self.sign_in_with_factors(action_context,command,pin,None)
    }
    pub fn authenticator_enabled(&self,actor:&ActorContext)->Result<bool>{self.identity.authenticator_enabled(actor)}
    pub fn begin_authenticator(&self,actor:&ActorContext,password:&str)->Result<crate::identity::service::authenticator::Enrollment>{self.identity.begin_authenticator(actor,password)}
    pub fn confirm_authenticator(&self,actor:&ActorContext,password:&str,code:String)->Result<()>{self.identity.confirm_authenticator(actor,password,code)}
    pub fn disable_authenticator(&self,actor:&ActorContext,password:&str,code:String)->Result<()>{self.identity.disable_authenticator(actor,password,code)}
    pub fn sign_in_with_factors(&self, action_context:&ActionContext, command:SignInCommand,pin:Option<&str>,factor:Option<&str>)->Result<SessionAuthenticationPayload>{
        // Failed sign-ins are throttled per username, and only a bounded number of
        // failures per minute are written to the event and audit logs.
        let limits = &self.abuse_limits;
        let attempted_username = command.username.clone();
        let username_key = attempted_username.trim().to_lowercase();
        if limits.sign_in_failures.is_limited(&username_key) {
            return Err(anyhow!("Too many failed sign-in attempts. Try again in a minute."));
        }
        match self.identity.sign_in_with_factors(action_context, command, pin, factor) {
            Ok(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(self.identity.session_authentication_payload(commit.value))
            }
            Err(error) => {
                // PIN failures have their own lockout; this limit is for passwords.
                let password_failure = error.downcast_ref::<IdentityAuthError>().is_some();
                if let Some(reason_code) = classify_sign_in_error(&error)
                    && (!password_failure || limits.sign_in_failures.allow(&username_key))
                    && limits.recorded_sign_in_failures.allow("all")
                {
                    let event = self.identity.record_sign_in_failed(
                        action_context,
                        &attempted_username,
                        reason_code,
                    )?;
                    self.event_bus.publish_committed(event)?;
                }
                Err(error)
            }
        }
    }

    /// Starts a session for a device whose Quick Connect code `user_id` approved.
    pub fn sign_in_approved_device(
        &self,
        action_context: &ActionContext,
        user_id: volt_model::identity::ids::UserId,
        device: crate::identity::model::DeviceRegistration,
        request_is_remote: bool,
    ) -> Result<SessionAuthenticationPayload> {
        let commit = self.identity.sign_in_approved_device(
            action_context,
            user_id,
            device,
            request_is_remote,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(self.identity.session_authentication_payload(commit.value))
    }

    pub fn refresh_session(
        &self,
        command: RefreshSessionCommand,
    ) -> Result<SessionAuthenticationPayload> {
        let action_context = self.system_action_context();
        self.refresh_session_with_action(&action_context, command)
    }

    pub fn refresh_session_with_action(
        &self,
        action_context: &ActionContext,
        command: RefreshSessionCommand,
    ) -> Result<SessionAuthenticationPayload> {
        self.refresh_session_with_pin_with_action(action_context,command,None)
    }
    pub fn refresh_session_with_pin_with_action(&self, action_context: &ActionContext, command: RefreshSessionCommand, pin: Option<&str>) -> Result<SessionAuthenticationPayload> {
        match self
            .identity
            .refresh_session_with_pin_with_action(action_context, command, pin)
        {
            Ok(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(self.identity.session_authentication_payload(commit.value))
            }
            Err(error) => {
                if let Some(reason_code) = classify_refresh_error(&error) {
                    let event = self
                        .identity
                        .record_refresh_failed(action_context, reason_code)?;
                    self.event_bus.publish_committed(event)?;
                }
                Err(error)
            }
        }
    }

    pub fn sign_out(&self, actor: &ActorContext, session_id: Option<SessionId>) -> Result<bool> {
        let action_context = self.system_action_context();
        self.sign_out_with_action(&action_context, actor, session_id)
    }

    pub fn sign_out_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        session_id: Option<SessionId>,
    ) -> Result<bool> {
        let target_session = match session_id.or_else(|| actor.session_id()) {
            Some(session_id) => self
                .identity
                .find_session(session_id)?
                .ok_or_else(|| anyhow!("session not found"))?,
            None => return Ok(false),
        };

        self.ensure_authorized(
            action_context,
            actor,
            "sign_out",
            self.authz
                .can_control_session(actor, target_session.id, target_session.user_id),
        )?;
        let commit = self.identity.sign_out_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            target_session,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    /// Whether `actor` may tell the app behind `session` what to play or show.
    pub fn can_control_session(&self, actor: &ActorContext, session: &SessionSummary) -> bool {
        self.authz
            .can_control_session(actor, session.id, session.user_id)
            .is_ok()
    }

    /// Ends the session behind a browser's saved refresh token. The token proves the
    /// browser holds that session, so an account locked with a PIN can be signed out
    /// here without unlocking it. Returns false when there is nothing left to end.
    pub fn sign_out_saved_session_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        refresh_token: &str,
    ) -> Result<bool> {
        let Some(session) = self
            .identity
            .session_for_refresh_token(refresh_token)?
            .filter(|session| session.user_id == user_id)
        else {
            return Ok(false);
        };
        let commit = self.identity.sign_out_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            session,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    /// Turns two-step verification off for someone who lost both their authenticator
    /// and their recovery codes. Only for the command line on the server computer.
    pub fn recover_authenticator_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<bool> {
        if !actor.is_system {
            bail!("Two-step verification can only be recovered on the server computer.");
        }
        if !self.identity.remove_authenticator(user_id)? {
            return Ok(false);
        }
        let event = self.audit.record_event(
            action_context,
            "identity.authenticator_recovered",
            &json!({ "userId": user_id }),
            AuditInsertRow {
                category: AuditCategory::Security,
                action: "recover_authenticator".into(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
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
        Ok(true)
    }

    pub fn viewer(&self, actor: &ActorContext) -> Option<UserAccount> {
        actor.user_account()
    }

    pub fn session(&self, actor: &ActorContext) -> Option<SessionSummary> {
        actor.session.clone()
    }

    pub fn users(&self, actor: &ActorContext) -> Result<Vec<UserAccount>> {
        self.authz
            .can_read_users(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.identity.list_users()
    }

    pub fn user(&self, actor: &ActorContext, user_id: UserId) -> Result<Option<UserAccount>> {
        self.authz
            .can_read_users(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.identity.find_user(user_id)
    }

    pub fn user_profile_image_asset(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<Option<UserProfileImageAsset>> {
        let Some(_user) = self.identity.find_user(user_id)? else {
            return Ok(None);
        };
        self.ensure_user_profile_image_access(actor, user_id)?;
        let Some(path) = profile_image_file(&self.user_profile_image_dir(user_id))? else {
            return Ok(None);
        };
        let Some(content_type) = image_content_type_from_path(&path) else {
            return Ok(None);
        };
        Ok(Some(UserProfileImageAsset {
            contents: fs::read(path)?,
            content_type,
        }))
    }

    pub fn save_user_profile_image(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        content_type: &str,
        encoded_contents: &[u8],
    ) -> Result<Option<()>> {
        if self.identity.find_user(user_id)?.is_none() {
            return Ok(None);
        }
        self.ensure_user_profile_image_access(actor, user_id)?;
        let extension = image_extension_from_content_type(content_type)
            .ok_or_else(|| anyhow!("incorrect ContentType"))?;
        let contents = decode_base64_image(encoded_contents)
            .ok_or_else(|| anyhow!("invalid base64 image data"))?;
        let directory = self.user_profile_image_dir(user_id);
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("profile.{extension}"));
        remove_existing_profile_image_files(&directory, &path)?;
        fs::write(path, contents)?;
        Ok(Some(()))
    }

    pub fn delete_user_profile_image(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<Option<()>> {
        if self.identity.find_user(user_id)?.is_none() {
            return Ok(None);
        }
        self.ensure_user_profile_image_access(actor, user_id)?;
        let directory = self.user_profile_image_dir(user_id);
        if directory.exists() {
            remove_existing_profile_image_files(&directory, Path::new(""))?;
        }
        Ok(Some(()))
    }

    fn ensure_user_profile_image_access(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<()> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if actor.is_admin()
            || actor
                .user_id()
                .is_some_and(|actor_user_id| actor_user_id == user_id)
        {
            Ok(())
        } else {
            bail!("forbidden")
        }
    }

    fn user_profile_image_dir(&self, user_id: UserId) -> PathBuf {
        self.config
            .database_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("user-images")
            .join(user_id.to_string())
    }

    /// People look after their own account; anyone else's needs user management.
    fn can_manage_account(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> crate::authz::model::AuthorizationResult<()> {
        if actor.user_id() == Some(user_id) {
            return self.authz.ensure_authenticated(actor);
        }
        self.authz.can_manage_users(actor)
    }

    pub fn set_user_display_name(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        display_name: &str,
    ) -> Result<UserAccount> {
        let action_context = self.system_action_context();
        self.set_user_display_name_with_action(&action_context, actor, user_id, display_name)
    }

    pub fn set_user_display_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        display_name: &str,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_display_name",
            self.can_manage_account(actor, user_id),
        )?;
        let commit = self.identity.set_user_display_name_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            UpdateUserDisplayNameCommand {
                user_id,
                display_name: display_name.to_string(),
            },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_name(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        username: &str,
    ) -> Result<UserAccount> {
        let action_context = self.system_action_context();
        self.set_user_name_with_action(&action_context, actor, user_id, username)
    }

    pub fn set_user_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        username: &str,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_name",
            self.authz.can_manage_users(actor),
        )?;
        let commit = self.identity.set_user_name_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            UpdateUserNameCommand {
                user_id,
                username: username.to_string(),
            },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_role(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        role: AssignableRole,
    ) -> Result<UserAccount> {
        let action_context = self.system_action_context();
        self.set_user_role_with_action(&action_context, actor, user_id, role)
    }

    pub fn set_user_role_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        role: AssignableRole,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_role",
            self.authz.can_manage_users(actor),
        )?;
        if let Some(target) = self.identity.find_user(user_id)? {
            let next_role: Role = role.into();
            if let Some(error) = self.role_change_guard(actor, &target, next_role)? {
                return Err(self.admin_guard_denied(action_context, actor, "set_user_role", user_id, error));
            }
        }
        if role == AssignableRole::Admin && !self.identity.profile_settings(user_id)?.rule.unrestricted() {
            bail!("Set the account age group to Adult before making it an administrator.");
        }
        let commit = self.identity.set_user_role_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            SetUserRoleCommand { user_id, role },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_disabled(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        disabled: bool,
    ) -> Result<UserAccount> {
        let action_context = self.system_action_context();
        self.set_user_disabled_with_action(&action_context, actor, user_id, disabled)
    }

    pub fn set_user_disabled_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        disabled: bool,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_disabled",
            self.authz.can_manage_users(actor),
        )?;
        if disabled && let Some(target) = self.identity.find_user(user_id)? {
            if let Some(error) = self.removal_guard(actor, &target)? {
                return Err(self.admin_guard_denied(
                    action_context,
                    actor,
                    "set_user_disabled",
                    user_id,
                    error,
                ));
            }
        }
        let commit = self.identity.set_user_disabled_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            SetUserDisabledCommand { user_id, disabled },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_policy(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        policy: UserPolicy,
    ) -> Result<UserAccount> {
        let action_context = self.system_action_context();
        self.set_user_policy_with_action(&action_context, actor, user_id, policy)
    }

    pub fn set_user_policy_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        policy: UserPolicy,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_policy",
            self.authz.can_manage_users(actor),
        )?;
        if self.owner_user_id()? == Some(user_id) {
            if !self.actor_is_owner(actor)? {
                return Err(anyhow!("Only the server owner can change the owner's policy."));
            }
            if policy.max_active_sessions == Some(0) {
                return Err(anyhow!("The server owner needs at least one active session."));
            }
        }
        let commit = self.identity.set_user_policy_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            SetUserPolicyCommand { user_id, policy },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn delete_user(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<Option<UserProfile>> {
        let action_context = self.system_action_context();
        self.delete_user_with_action(&action_context, actor, user_id)
    }

    pub fn delete_user_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<Option<UserProfile>> {
        self.ensure_authorized(
            action_context,
            actor,
            "delete_user",
            self.authz.can_manage_users(actor),
        )?;
        if let Some(target) = self.identity.find_user(user_id)? {
            if let Some(error) = self.removal_guard(actor, &target)? {
                return Err(self.admin_guard_denied(action_context, actor, "delete_user", user_id, error));
            }
        }
        let Some(commit) = self.identity.delete_user_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            DeleteUserCommand { user_id },
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    /// Admin-created account (GraphQL `createUser`): requires the users-manage
    /// permission, and only admins may create another admin.
    pub fn create_user_as_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: CreateUserCommand,
    ) -> Result<UserAccount> {
        self.ensure_authorized(
            action_context,
            actor,
            "create_user",
            self.authz.can_manage_users(actor),
        )?;
        if Role::from(command.role) != Role::User && !actor.is_admin() {
            let error = AdminGuardError::AdminRequired;
            let denial = self.record_admin_guard_denial(action_context, actor, "create_user", None, error);
            return Err(denial);
        }
        let commit = self.identity.create_user_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        self.publish_action_commit(&commit)?;
        self.identity
            .find_user(commit.value.id)?
            .ok_or_else(|| anyhow!("created user was not found"))
    }

    /// The current server owner. It is always an admin and is
    /// protected from demotion, disabling and deletion.
    pub fn owner_user_id(&self) -> Result<Option<UserId>> {
        self.identity.owner_user_id()
    }

    /// True for the signed-in server owner and for server-internal callers.
    /// API keys can only be issued by the owner, so they carry owner authority.
    pub fn actor_is_owner(&self, actor: &ActorContext) -> Result<bool> {
        if actor.is_system {
            return Ok(true);
        }
        Ok(actor.user_id().is_some() && self.owner_user_id()? == actor.user_id())
    }

    pub fn ensure_owner(&self, actor: &ActorContext) -> Result<()> {
        if self.actor_is_owner(actor)? {
            Ok(())
        } else {
            Err(anyhow!("Only the server owner can perform this action."))
        }
    }

    fn role_change_guard(
        &self,
        actor: &ActorContext,
        target: &UserAccount,
        next_role: Role,
    ) -> Result<Option<AdminGuardError>> {
        let current_role = target.profile.role;
        if current_role == next_role {
            return Ok(None);
        }
        if (next_role == Role::Admin || current_role == Role::Admin) && !actor.is_admin() {
            return Ok(Some(AdminGuardError::AdminRequired));
        }
        if next_role != Role::Admin && self.owner_user_id()? == Some(target.profile.id) {
            return Ok(Some(AdminGuardError::OwnerProtected));
        }
        if current_role == Role::Admin && !target.profile.disabled && self.is_last_enabled_admin()? {
            return Ok(Some(AdminGuardError::LastAdmin));
        }
        Ok(None)
    }

    /// Disabling or deleting an account.
    fn removal_guard(
        &self,
        actor: &ActorContext,
        target: &UserAccount,
    ) -> Result<Option<AdminGuardError>> {
        if self.owner_user_id()? == Some(target.profile.id) {
            return Ok(Some(AdminGuardError::OwnerProtected));
        }
        if target.profile.role == Role::Admin {
            if !actor.is_admin() {
                return Ok(Some(AdminGuardError::AdminRequired));
            }
            if !target.profile.disabled && self.is_last_enabled_admin()? {
                return Ok(Some(AdminGuardError::LastAdmin));
            }
        }
        Ok(None)
    }

    fn is_last_enabled_admin(&self) -> Result<bool> {
        Ok(self.identity.count_enabled_admin_users()? <= 1)
    }

    pub(super) fn admin_guard_denied(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
        user_id: UserId,
        error: AdminGuardError,
    ) -> anyhow::Error {
        self.record_admin_guard_denial(action_context, actor, attempted_action, Some(user_id), error)
    }

    /// Writes a denied identity audit row for a guarded role/access change and
    /// returns the typed error for the caller. A failure to audit never masks
    /// the guard error itself.
    fn record_admin_guard_denial(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
        user_id: Option<UserId>,
        error: AdminGuardError,
    ) -> anyhow::Error {
        let recorded = self.audit.record_event(
            action_context,
            AUTHORIZATION_DENIED_TOPIC,
            &AuthorizationDenied {
                reason_code: error.reason_code().to_string(),
                attempted_action: attempted_action.to_string(),
            },
            AuditInsertRow {
                category: AuditCategory::Identity,
                action: attempted_action.to_string(),
                outcome: AuditOutcome::Denied,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: user_id.map(|user_id| AuditResourceRef {
                    kind: "user".to_string(),
                    id: user_id.to_string(),
                }),
                target: None,
                summary_json: json!({
                    "reason_code": error.reason_code(),
                    "error_code": error.code(),
                }),
            },
        );
        if let Ok(event) = recorded {
            let _ = self.event_bus.publish_committed(event);
        }
        error.into()
    }

    pub fn change_my_password(
        &self,
        actor: &ActorContext,
        current_password: &str,
        new_password: &str,
    ) -> Result<SessionAuthenticationPayload> {
        let action_context = self.system_action_context();
        self.change_my_password_with_action(&action_context, actor, current_password, new_password)
    }

    pub fn change_my_password_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        current_password: &str,
        new_password: &str,
    ) -> Result<SessionAuthenticationPayload> {
        self.ensure_authorized(
            action_context,
            actor,
            "change_my_password",
            self.authz.ensure_authenticated(actor),
        )?;
        let commit = self.identity.change_my_password_with_action(
            action_context,
            actor,
            ChangeMyPasswordCommand {
                current_password: current_password.to_string(),
                new_password: new_password.to_string(),
                request_is_remote: actor.request_is_remote,
            },
        )?;
        self.publish_action_commit(&commit)?;
        let refreshed_actor = self.authenticate_access_token(
            &commit.value.authenticated.access_token,
            actor.request_is_remote,
        )?;
        Ok(self.identity.session_authentication_payload(
            crate::identity::service::AuthenticatedActor {
                session: commit.value.authenticated,
                actor: refreshed_actor,
            },
        ))
    }

    pub fn set_user_password(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        new_password: &str,
    ) -> Result<bool> {
        let action_context = self.system_action_context();
        self.set_user_password_with_action(&action_context, actor, user_id, new_password)
    }

    pub fn set_user_password_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        new_password: &str,
    ) -> Result<bool> {
        self.reset_password_with_action(action_context, actor, user_id, new_password, false)
    }

    pub fn complete_required_password_change(&self, username: &str, current: &str, new: &str, factor: Option<String>, remote: bool) -> Result<bool> {
        // This checks a password without signing in, so it shares sign-in's limit on
        // wrong guesses.
        let limits = &self.abuse_limits;
        let username_key = username.trim().to_lowercase();
        if limits.sign_in_failures.is_limited(&username_key) {
            return Err(anyhow!("Too many failed sign-in attempts. Try again in a minute."));
        }
        self.identity
            .complete_required_password_change(username, current, new, factor, remote)
            .inspect_err(|error| {
                if error.downcast_ref::<IdentityAuthError>().is_some() {
                    limits.sign_in_failures.allow(&username_key);
                }
            })?;
        Ok(true)
    }

    pub fn reset_password_with_action(&self, action_context: &ActionContext, actor: &ActorContext, user_id: UserId, new_password: &str, must_change: bool) -> Result<bool> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_user_password",
            self.authz.can_manage_users(actor),
        )?;
        self.ensure_password_resettable(action_context, actor, "set_user_password", user_id)?;
        let commit = self.identity.reset_password_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            SetUserPasswordCommand {
                user_id,
                new_password: new_password.to_string(),
            }, must_change, !actor.is_system,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    pub fn set_startup_user_password(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        new_password: &str,
    ) -> Result<bool> {
        let action_context = self.system_action_context();
        self.set_startup_user_password_with_action(&action_context, actor, user_id, new_password)
    }

    pub fn set_startup_user_password_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        new_password: &str,
    ) -> Result<bool> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_startup_user_password",
            self.authz.can_manage_users(actor),
        )?;
        let commit = self.identity.set_user_password_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            SetUserPasswordCommand {
                user_id,
                new_password: new_password.to_string(),
            },
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    pub fn revoke_user_sessions(&self, actor: &ActorContext, user_id: UserId) -> Result<u32> {
        let action_context = self.system_action_context();
        self.revoke_user_sessions_with_action(&action_context, actor, user_id)
    }

    pub fn revoke_user_sessions_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<u32> {
        self.ensure_authorized(
            action_context,
            actor,
            "revoke_user_sessions",
            self.can_manage_account(actor, user_id),
        )?;
        let commit = self.identity.revoke_user_sessions_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            None,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn transfer_ownership_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        recipient: UserId,
        password: &str,
    ) -> Result<bool> {
        let commit = self.identity.transfer_ownership_with_action(
            action_context,
            actor,
            recipient,
            password,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    pub fn signing_key_status(&self, actor: &ActorContext) -> Result<Option<(String, i64)>> {
        self.identity.signing_key_status(actor)
    }

    pub fn rotate_server_credentials_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        password: &str,
    ) -> Result<bool> {
        let commit =
            self.identity
                .rotate_server_credentials_with_action(action_context, actor, password)?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    pub fn rotate_jwt_signing_key(&self, actor: &ActorContext) -> Result<bool> {
        let action_context = self.system_action_context();
        self.rotate_jwt_signing_key_with_action(&action_context, actor)
    }

    pub fn rotate_jwt_signing_key_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
    ) -> Result<bool> {
        self.ensure_authorized(
            action_context,
            actor,
            "rotate_jwt_signing_key",
            self.authz.ensure_authenticated(actor),
        )?;
        if !actor.is_admin() {
            return Err(anyhow!("admin access required"));
        }
        let commit = self.identity.rotate_jwt_signing_key_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            actor.user_id(),
        )?;
        self.publish_action_commit(&commit)?;
        Ok(true)
    }

    pub fn sessions(&self, actor: &ActorContext) -> Result<Vec<SessionSummary>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if actor.has_global(GlobalEntitlement::SessionsViewAny)
            || actor.has_global(GlobalEntitlement::SessionsControlAny)
            || actor.is_admin()
        {
            return self.identity.list_sessions();
        }

        match actor.user_id() {
            Some(user_id) => self.identity.list_sessions_for_user(user_id),
            None => Ok(Vec::new()),
        }
    }

    pub fn session_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &SESSION_EVENT_TOPICS,
            limit,
        )
    }

    pub fn find_session(&self, session_id: SessionId) -> Result<Option<SessionSummary>> {
        self.identity.find_session(session_id)
    }

    pub fn devices(&self, actor: &ActorContext) -> Result<Vec<DeviceProfile>> {
        if !actor.is_authenticated() && !actor.is_system {
            return Ok(Vec::new());
        }

        let mut visible = Vec::new();
        for device in self.devices.list_devices()? {
            if self.authz.can_view_device(actor, device.id).is_ok() {
                visible.push(device);
            }
        }
        Ok(visible)
    }

    pub fn device_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        if !actor.is_authenticated() && !actor.is_system {
            bail!("authenticated actor required for device events");
        }
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &DEVICE_EVENT_TOPICS,
            limit,
        )
    }

    pub fn device(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
    ) -> Result<Option<DeviceProfile>> {
        self.authz
            .can_view_device(actor, device_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self
            .devices
            .list_devices()?
            .into_iter()
            .find(|device| device.id == device_id))
    }

    /// The device behind a session. People can always name the devices they are
    /// signed in on, even ones they may not control.
    pub fn session_device(
        &self,
        actor: &ActorContext,
        session_user_id: UserId,
        device_id: DeviceId,
    ) -> Result<Option<DeviceProfile>> {
        if actor.user_id() != Some(session_user_id)
            && self.authz.can_view_device(actor, device_id).is_err()
        {
            return Ok(None);
        }
        Ok(self
            .devices
            .list_devices()?
            .into_iter()
            .find(|device| device.id == device_id))
    }

    pub fn current_device(&self, actor: &ActorContext) -> Result<Option<DeviceProfile>> {
        if !actor.is_authenticated() && !actor.is_system {
            return Ok(None);
        }
        let Some(device_id) = actor.device_id() else {
            return Ok(None);
        };
        Ok(self
            .devices(actor)?
            .into_iter()
            .find(|device| device.id == device_id))
    }

    pub fn rename_current_device(&self, actor: &ActorContext, name: &str) -> Result<DeviceProfile> {
        let action_context = self.system_action_context();
        self.rename_current_device_with_action(&action_context, actor, name)
    }

    pub fn rename_current_device_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        name: &str,
    ) -> Result<DeviceProfile> {
        self.ensure_authorized(
            action_context,
            actor,
            "rename_current_device",
            self.authz.ensure_authenticated(actor),
        )?;
        let device_id = actor
            .device_id()
            .ok_or_else(|| anyhow!("device context required"))?;
        let commit = self.devices.rename_device_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            device_id,
            name,
        )?;
        self.publish_action_commit(&commit)?;
        self.devices(actor)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| anyhow!("device not found"))
    }

    pub fn rename_device_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        device_id: DeviceId,
        name: &str,
    ) -> Result<DeviceProfile> {
        self.ensure_authorized(
            action_context,
            actor,
            "rename_device",
            self.authz.can_manage_device(actor, device_id),
        )?;
        let commit = self.devices.rename_device_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            device_id,
            name,
        )?;
        self.publish_action_commit(&commit)?;
        self.devices(actor)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| anyhow!("device not found"))
    }

    pub fn set_device_custom_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        device_id: DeviceId,
        custom_name: Option<&str>,
    ) -> Result<DeviceProfile> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_device_custom_name",
            self.authz.can_manage_device(actor, device_id),
        )?;
        let commit = self.devices.set_device_custom_name_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            device_id,
            custom_name,
        )?;
        self.publish_action_commit(&commit)?;
        self.devices(actor)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| anyhow!("device not found"))
    }

    pub fn update_device_capabilities(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<DeviceProfile> {
        let action_context = self.system_action_context();
        self.update_device_capabilities_with_action(&action_context, actor, device_id, capabilities)
    }

    pub fn update_device_capabilities_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<DeviceProfile> {
        let authorization = if actor
            .device_id()
            .is_some_and(|current| current == device_id)
        {
            self.authz.ensure_authenticated(actor)
        } else {
            self.authz.can_manage_device(actor, device_id)
        };
        self.ensure_authorized(
            action_context,
            actor,
            "update_device_capabilities",
            authorization,
        )?;
        let commit = self.devices.update_device_capabilities_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            device_id,
            capabilities,
        )?;
        self.publish_action_commit(&commit)?;
        self.devices(actor)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| anyhow!("device not found"))
    }

    pub fn delete_device_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        device_id: DeviceId,
    ) -> Result<DeviceId> {
        self.ensure_authorized(
            action_context,
            actor,
            "delete_device",
            self.authz.can_manage_device(actor, device_id),
        )?;
        let commit = self.devices.delete_device_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            device_id,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }
}

fn image_extension_from_content_type(content_type: &str) -> Option<&'static str> {
    match content_type
        .split(';')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_ascii_lowercase()
        .as_str()
    {
        "image/bmp" => Some("bmp"),
        "image/gif" => Some("gif"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        // SVG can carry script, so uploaded images must be raster formats.
        "image/webp" => Some("webp"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        _ => None,
    }
}

fn image_content_type_from_path(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)?
        .as_str()
    {
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

fn decode_base64_image(encoded_contents: &[u8]) -> Option<Vec<u8>> {
    let compact = encoded_contents
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    STANDARD.decode(compact).ok()
}

fn profile_image_file(directory: &Path) -> Result<Option<PathBuf>> {
    if !directory.is_dir() {
        return Ok(None);
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.starts_with("profile.") && image_content_type_from_path(&path).is_some() {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn remove_existing_profile_image_files(directory: &Path, keep_path: &Path) -> Result<()> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path == keep_path {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.starts_with("profile.") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn classify_sign_in_error(error: &anyhow::Error) -> Option<&'static str> {
    if let Some(pin)=error.downcast_ref::<crate::identity::profile::ProfileError>() {return Some(pin.code());}
    error
        .downcast_ref::<IdentityAuthError>()
        .and_then(|error| error.sign_in_reason_code())
}

fn classify_refresh_error(error: &anyhow::Error) -> Option<&'static str> {
    if let Some(pin)=error.downcast_ref::<crate::identity::profile::ProfileError>() {return Some(pin.code());}
    error
        .downcast_ref::<IdentityAuthError>()
        .and_then(|error| error.refresh_reason_code())
}
