use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::{Result, anyhow, bail};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use serde_json::json;
use volt_model::audit::{REFRESH_FAILED_TOPIC, RefreshFailed, SIGN_IN_FAILED_TOPIC, SignInFailed};
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::{DeviceAction, GlobalEntitlement, Role, SessionAction};
use volt_model::identity::auth::AuthProvider;
use volt_model::identity::events::{
    GLOBAL_ENTITLEMENT_GRANTED_TOPIC, GlobalEntitlementGranted, JWT_SIGNING_KEY_ROTATED_TOPIC,
    JwtSigningKeyRotated, PASSWORD_CHANGED_TOPIC, PasswordChanged,
    SCOPED_ENTITLEMENT_GRANTED_TOPIC, SESSION_REFRESHED_TOPIC, SESSION_REVOKED_TOPIC,
    SESSION_STARTED_TOPIC, ScopedEntitlementGranted, ScopedEntitlementValue, SessionRefreshed,
    SessionRevoked, SessionStarted, USER_BOOTSTRAPPED_TOPIC, USER_CREATED_TOPIC,
    USER_DELETED_TOPIC, USER_POLICY_UPDATED_TOPIC, USER_SESSIONS_REVOKED_TOPIC, USER_UPDATED_TOPIC,
    UserBootstrapped, UserCreated, UserDeleted, UserPolicyUpdated, UserSessionsRevoked,
    UserUpdated,
};
use volt_model::identity::ids::{SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{
    AuthenticationMethod, SessionAuthenticationPayload, SessionSummary,
};
use volt_model::identity::user::{UserAccount, UserProfile};

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef, AuditTargetRef,
};
use crate::authz::model::ActorContext;
use crate::identity::model::{
    ACCESS_TOKEN_TTL_SECS, AccountValidationError, AdminGuardError, MAX_USERNAME_CHARS,
    AccessTokenClaims, AuthenticatedSession, ChangeMyPasswordCommand,
    CreateUserCommand, DeleteUserCommand, GrantGlobalEntitlementCommand,
    GrantScopedEntitlementCommand, IdentityAuthError, JWT_AUDIENCE, JWT_ISSUER,
    PasswordChangeOutcome, PasswordCredentialRecord, REFRESH_SESSION_MAX_LIFETIME_MS,
    REFRESH_TOKEN_TTL_MS, RefreshSessionCommand, ScopedEntitlement, SetUserDisabledCommand,
    SetUserPasswordCommand, SetUserPolicyCommand, SetUserRoleCommand, SignInCommand, StoredUser,
    TokenBundle, UpdateUserDisplayNameCommand, UpdateUserNameCommand,
};
use crate::identity::password_rules::check_new_password;
use crate::identity::persistence::IdentityStore;
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::StoreDatastore;

pub mod authenticator;
pub mod library_access;
mod password_change;

#[derive(thiserror::Error, Debug)]
#[error("Change your temporary password to continue.")]
pub struct PasswordChangeRequired;
mod events;
mod account_links;
mod quick_connect;
mod single_sign_on;
mod tokens;

use self::tokens::{
    refresh_token_hash, refresh_token_id, verify_refresh_token, verify_unknown_account,
};
pub(crate) use self::account_links::NewAccountLink;
pub(crate) use self::tokens::{hash_secret, verify_secret};
use crate::identity::profile::{AgeGroup, PinChange, ProfileError, ProfileSettings};

#[derive(Debug, Clone)]
pub struct IdentityService {
    store: IdentityStore,
    password_credential_cache: Arc<RwLock<HashMap<UserId, PasswordCredentialRecord>>>,
    jwt_signing_seed_cache: Arc<RwLock<Option<String>>>,
    signing_key_rotation: Arc<Mutex<()>>,
}

#[derive(Debug, Clone)]
pub struct AuthenticatedActor {
    pub session: AuthenticatedSession,
    pub actor: ActorContext,
}

struct SignInActionCommit {
    session: SessionSummary,
    token_bundle: TokenBundle,
    primary_event: EventEnvelope,
}

impl IdentityService {
    pub fn profile_settings(&self,user:UserId)->Result<ProfileSettings> {self.store.profile_settings(user)}
    pub(crate) fn unlock_profile(&self, user: UserId, device: volt_model::identity::ids::DeviceId) -> Result<()> {
        self.store.activate_profile(user, device, None)
    }
    pub(crate) fn set_profile_settings(&self,user:UserId,age:AgeGroup,pin:PinChange,rule:Option<super::profile::ViewingRule>)->Result<ProfileSettings>{self.store.set_profile_settings(user,age,pin,rule)}
    pub fn ensure_profile_unlocked(&self,user:UserId,device:volt_model::identity::ids::DeviceId)->Result<()> {
        if self.store.must_change_password(user)? { return Err(PasswordChangeRequired.into()); }
        if self.store.unlocked_profile_revision(user,device)?.is_none() {return Err(ProfileError::PinRequired.into());} Ok(())
    }
    pub fn lock_profile(&self,user:UserId,device:volt_model::identity::ids::DeviceId)->Result<()>{self.store.lock_profile(user,device)}

    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: IdentityStore::new(datastore),
            password_credential_cache: Arc::new(RwLock::new(HashMap::new())),
            jwt_signing_seed_cache: Arc::new(RwLock::new(None)),
            signing_key_rotation: Arc::new(Mutex::new(())),
        }
    }

    pub fn anonymous_actor(&self, request_is_remote: bool) -> ActorContext {
        ActorContext::anonymous(request_is_remote)
    }

    pub fn system_actor(&self) -> ActorContext {
        ActorContext::system()
    }

    pub fn bootstrap_owner(
        &self,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<UserProfile> {
        let username = normalize_non_empty(username, "username")?;
        let display_name = normalize_non_empty(display_name, "display name")?;
        let users = self.store.list_users()?;

        if let Some(existing) = users.iter().find(|stored| stored.user.username == username) {
            return Ok(existing.user.clone());
        }

        if !users.is_empty() {
            bail!("owner has already been bootstrapped");
        }

        let user = UserProfile {
            id: UserId::new(),
            username,
            display_name,
            role: Role::Admin,
            disabled: false,
        };
        check_new_password(password, &user.username)?;
        let password_hash = hash_secret(password)?;
        self.store
            .create_user(user.clone(), &password_hash, &UserPolicy::default())?;
        self.refresh_cached_password_credential(user.id)?;
        Ok(user)
    }

    pub fn bootstrap_owner_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<ActionCommit<UserProfile>> {
        let username = normalize_non_empty(username, "username")?;
        let display_name = normalize_non_empty(display_name, "display name")?;
        let users = self.store.list_users()?;

        if let Some(existing) = users.iter().find(|stored| stored.user.username == username) {
            let existing_user = existing.user.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            return self.store.with_transaction(move |transaction| {
                let existing_user = existing_user.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                Box::pin(async move {
                    let event = insert_event_log_row_tx(
                        transaction,
                        USER_BOOTSTRAPPED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(UserBootstrapped {
                            user: existing_user.clone(),
                        })?,
                    )
                    .await?;
                    insert_audit_log_row_tx(
                        transaction,
                        &event,
                        &AuditInsertRow {
                            category: AuditCategory::Identity,
                            action: "bootstrap_owner".to_string(),
                            outcome: AuditOutcome::Succeeded,
                            origin: action_context.origin,
                            actor: audit_actor,
                            resource: Some(AuditResourceRef {
                                kind: "user".to_string(),
                                id: existing_user.id.to_string(),
                            }),
                            target: None,
                            summary_json: json!({
                                "username": existing_user.username,
                                "display_name": existing_user.display_name,
                            }),
                        },
                    )
                    .await?;
                    Ok(ActionCommit::new(existing_user, event))
                })
            });
        }

        if !users.is_empty() {
            bail!("owner has already been bootstrapped");
        }

        let user = UserProfile {
            id: UserId::new(),
            username,
            display_name,
            role: Role::Admin,
            disabled: false,
        };
        check_new_password(password, &user.username)?;
        let password_hash = hash_secret(password)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = user.clone();
        let tx_password_hash = password_hash.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let user = tx_user.clone();
            let password_hash = tx_password_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                store
                    .create_user_in(transaction, &user, &password_hash, &UserPolicy::default())
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_BOOTSTRAPPED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserBootstrapped { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "bootstrap_owner".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "username": user.username,
                            "display_name": user.display_name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(user, event))
            })
        })?;
        self.refresh_cached_password_credential(user.id)?;
        Ok(commit)
    }

    pub fn create_user(&self, command: CreateUserCommand) -> Result<UserProfile> {
        let user = UserProfile {
            id: UserId::new(),
            username: self.available_username(&command.username)?,
            display_name: normalize_non_empty(&command.display_name, "display name")?,
            role: command.role.into(),
            disabled: false,
        };
        let password = normalize_non_empty(&command.password, "password")?;
        check_new_password(&password, &user.username)?;
        let password_hash = hash_secret(&password)?;
        self.store
            .create_user(user.clone(), &password_hash, &UserPolicy::default())?;
        self.refresh_cached_password_credential(user.id)?;
        Ok(user)
    }

    pub fn create_user_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: CreateUserCommand,
    ) -> Result<ActionCommit<UserProfile>> {
        self.create_user_with_audit_action(action_context, audit_actor, command, "create_user")
    }

    /// Self-service account creation: same username rules as admin-created users,
    /// always the default non-admin role and policy, audited as `create_account`.
    pub fn create_account_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<ActionCommit<UserProfile>> {
        self.create_user_with_audit_action(
            action_context,
            audit_actor,
            CreateUserCommand {
                username: username.to_string(),
                display_name: display_name.to_string(),
                password: password.to_string(),
                role: volt_model::identity::access::AssignableRole::User,
            },
            "create_account",
        )
    }

    fn available_username(&self, username: &str) -> Result<String> {
        let username = validate_username(username)?;
        if self.store.find_user_by_username(&username)?.is_some() {
            return Err(AccountValidationError::UsernameTaken.into());
        }
        Ok(username)
    }

    fn create_user_with_audit_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: CreateUserCommand,
        audit_action: &'static str,
    ) -> Result<ActionCommit<UserProfile>> {
        let user = UserProfile {
            id: UserId::new(),
            username: self.available_username(&command.username)?,
            display_name: normalize_non_empty(&command.display_name, "display name")?,
            role: command.role.into(),
            disabled: false,
        };
        let password = normalize_non_empty(&command.password, "password")?;
        check_new_password(&password, &user.username)?;
        let password_hash = hash_secret(&password)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = user.clone();
        let tx_password_hash = password_hash.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let user = tx_user.clone();
            let password_hash = tx_password_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                store
                    .create_user_in(transaction, &user, &password_hash, &UserPolicy::default())
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_CREATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserCreated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: audit_action.to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "username": user.username,
                            "display_name": user.display_name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(user, event))
            })
        })?;
        self.refresh_cached_password_credential(user.id)?;
        Ok(commit)
    }

    /// Whether the account behind `username` has ever been signed in on the device.
    pub(crate) fn has_signed_in_on(&self, username: &str, client_device_id: &str) -> Result<bool> {
        match self.store.find_user_by_username(username.trim())? {
            Some((found, _)) => self.store.has_signed_in_on(found.user.id, client_device_id),
            None => Ok(false),
        }
    }

    pub(crate) fn list_users(&self) -> Result<Vec<UserAccount>> {
        Ok(self
            .store
            .list_users()?
            .into_iter()
            .map(|stored| stored.account())
            .collect())
    }

    pub fn find_user(&self, user_id: UserId) -> Result<Option<UserAccount>> {
        Ok(self
            .store
            .find_user_by_id(user_id)?
            .map(|stored| stored.account()))
    }

    pub fn count_enabled_admin_users(&self) -> Result<u32> {
        self.store.count_enabled_admin_users()
    }

    /// The current server owner; see [`AdminGuardError`].
    pub fn owner_user_id(&self) -> Result<Option<UserId>> {
        self.store.owner_user_id()
    }

    pub fn owner_bootstrap_allowed(&self) -> Result<bool> {
        Ok(self.store.list_users()?.is_empty())
    }

    pub fn auth_providers(&self) -> Vec<AuthProvider> {
        vec![AuthProvider::LocalPassword]
    }

    pub fn signing_key_status(&self, actor: &ActorContext) -> Result<Option<(String, i64)>> {
        if actor.session.is_none() || !actor.is_admin() || self.owner_user_id()? != actor.user_id()
        {
            return Ok(None);
        }
        self.store.signing_key_status().map(Some)
    }

    /// Checks that the signed-in owner is really present before a sensitive step.
    pub fn confirm_owner_password(&self, actor: &ActorContext, password: &str) -> Result<()> {
        self.verify_owner_password(actor, password).map(|_| ())
    }

    fn verify_owner_password(
        &self,
        actor: &ActorContext,
        password: &str,
    ) -> Result<super::persistence::VerifiedAccount> {
        let owner = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated owner required"))?;
        if !actor.is_admin() || self.owner_user_id()? != Some(owner) {
            bail!("Only the current server owner can perform this action.");
        }
        self.verify_own_password(actor, password)
    }

    /// Checks that whoever is using this session knows the account's password.
    pub(crate) fn verify_own_password(
        &self,
        actor: &ActorContext,
        password: &str,
    ) -> Result<super::persistence::VerifiedAccount> {
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to manage your account."))?;
        let session = actor
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("A signed-in session is required."))?;
        let credential = self
            .store
            .password_credential_for_user(user_id)?
            .ok_or_else(|| anyhow!("Invalid current password."))?;
        verify_secret(password, &credential.password_hash)
            .map_err(|_| anyhow!("Invalid current password."))?;
        Ok(super::persistence::VerifiedAccount {
            user_id,
            session_id: session.id,
            password_hash: credential.password_hash,
        })
    }

    pub fn transfer_ownership_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        recipient: UserId,
        current_password: &str,
    ) -> Result<ActionCommit<()>> {
        let owner = self.verify_owner_password(actor, current_password)?;
        if owner.user_id == recipient {
            bail!("Choose another administrator.");
        }
        let store = self.store.clone();
        let correlation_id = action_context.correlation_id;
        let audit_actor = AuditActorRef::from_actor(actor);
        let origin = action_context.origin;
        self.store.with_transaction(move |tx| {
            let store = store.clone();
            let owner = owner.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                store.transfer_owner_in(tx, &owner, recipient).await?;
                let summary = json!({ "previousOwnerId": owner.user_id.to_string(), "ownerId": recipient.to_string() });
                let event = insert_event_log_row_tx(tx, "identity.ownership_transferred".into(), Some(correlation_id), summary.clone()).await?;
                insert_audit_log_row_tx(tx, &event, &AuditInsertRow {
                    category: AuditCategory::Security, action: "transfer_ownership".into(),
                    outcome: AuditOutcome::Succeeded, origin,
                    actor: audit_actor, resource: Some(AuditResourceRef { kind: "server".into(), id: "volt".into() }),
                    target: None, summary_json: summary,
                }).await?;
                Ok(ActionCommit::new((), event))
            })
        })
    }

    pub fn rotate_jwt_signing_key(&self) -> Result<()> {
        // Keep transaction commit order and the cached signing seed in sync.
        let _rotation = self.signing_key_rotation.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let next_seed = self.store.rotate_jwt_signing_seed()?;
        self.set_cached_jwt_signing_seed(next_seed)?;
        Ok(())
    }

    pub fn rotate_jwt_signing_key_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        rotated_by_user_id: Option<UserId>,
    ) -> Result<ActionCommit<()>> {
        self.rotate_signing_credentials(action_context, audit_actor, rotated_by_user_id, None)
    }

    pub fn rotate_server_credentials_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        current_password: &str,
    ) -> Result<ActionCommit<()>> {
        let owner = self.verify_owner_password(actor, current_password)?;
        self.rotate_signing_credentials(
            action_context,
            AuditActorRef::from_actor(actor),
            Some(owner.user_id),
            Some(owner),
        )
    }

    fn rotate_signing_credentials(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        rotated_by_user_id: Option<UserId>,
        revoke_for_owner: Option<super::persistence::VerifiedAccount>,
    ) -> Result<ActionCommit<()>> {
        // Keep transaction commit order and the cached signing seed in sync.
        let _rotation = self.signing_key_rotation.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let (commit, next_seed) = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let revoke_for_owner = revoke_for_owner.clone();
            Box::pin(async move {
                let revoked = if let Some(owner) = revoke_for_owner {
                    store.verify_owner_in(transaction, &owner).await?;
                    Some(store.revoke_all_sessions_in(transaction).await?)
                } else {
                    None
                };
                let next_seed = store.rotate_jwt_signing_seed_in(transaction).await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    JWT_SIGNING_KEY_ROTATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(JwtSigningKeyRotated { rotated_by_user_id })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: if revoked.is_some() {
                            "rotate_server_credentials"
                        } else {
                            "rotate_jwt_signing_key"
                        }
                        .into(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "server".to_string(),
                            id: "volt".to_string(),
                        }),
                        target: None,
                        summary_json: revoked
                            .map_or_else(|| json!({}), |count| json!({"revokedSessions": count})),
                    },
                )
                .await?;
                Ok((ActionCommit::new((), event), next_seed))
            })
        })?;
        self.set_cached_jwt_signing_seed(next_seed)?;
        Ok(commit)
    }

    pub fn sign_in(&self, command: SignInCommand) -> Result<AuthenticatedActor> { self.sign_in_with_pin(command,None) }
    pub fn sign_in_with_pin(&self, command: SignInCommand, pin: Option<&str>) -> Result<AuthenticatedActor> {
        Ok(self.sign_in_with_pin_with_action(&ActionContext::system(), command, pin)?.value)
    }

    pub fn sign_in_with_action(
        &self,
        action_context: &ActionContext,
        command: SignInCommand,
    ) -> Result<ActionCommit<AuthenticatedActor>> {
        self.sign_in_with_pin_with_action(action_context,command,None)
    }
    pub fn sign_in_with_pin_with_action(&self, action_context: &ActionContext, command: SignInCommand, pin: Option<&str>) -> Result<ActionCommit<AuthenticatedActor>> {
        self.sign_in_with_factors(action_context,command,pin,None)
    }
    pub fn sign_in_with_factors(&self, action_context:&ActionContext, command:SignInCommand, pin:Option<&str>, factor:Option<&str>) -> Result<ActionCommit<AuthenticatedActor>> {
        let factor = factor.map(str::to_owned);
        let username = normalize_non_empty(&command.username, "username")?;
        let (stored_user, password_credential) = self
            .store
            .find_user_by_username(&username)?
            .ok_or_else(|| {
                verify_unknown_account(&command.password);
                IdentityAuthError::InvalidCredentials
            })?;
        verify_secret(&command.password, &password_credential.password_hash)
            .map_err(|_| IdentityAuthError::InvalidCredentials)?;
        self.ensure_session_allowed(&stored_user, command.request_is_remote)?;
        let pin_revision = self.store.verify_profile_pin(stored_user.user.id, pin)?;
        let verified_hash = password_credential.password_hash.clone();
        self.jwt_signing_key()?;

        let service = self.clone();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let tx_command = command.clone();
        let tx_stored_user = stored_user.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let service = service.clone();
            let store = store.clone();
            let action_context = action_context.clone();
            let command = tx_command.clone();
            let stored_user = tx_stored_user.clone();
            let factor = factor.clone();
            let verified_hash = verified_hash.clone();
            Box::pin(async move {
                if let Err(e) = authenticator::verify(transaction,stored_user.user.id,factor.as_deref(),authenticator::Purpose::Login).await? {
                    return Ok(Err(e));
                }
                use crate::persistence::sql::runtime::SqlArg;
                let current = transaction.execute("UPDATE password_credentials SET must_change=must_change WHERE user_id={} AND password_hash={} AND must_change=0", &[SqlArg::Text(stored_user.user.id.to_string()), SqlArg::Text(verified_hash)]).await?;
                if current != 1 { return Err(IdentityAuthError::InvalidCredentials.into()); }
                let device_id = store.upsert_device_in(transaction, &command.device).await?;
                let session = store
                    .create_session_in(
                        transaction,
                        stored_user.user.id,
                        device_id,
                        AuthenticationMethod::LocalPassword,
                    )
                    .await?;
                let token_bundle = service.issue_token_bundle(&stored_user.user, &session)?;
                let (refresh_token_id, refresh_token_hash) =
                    refresh_token_hash(&token_bundle.refresh_token)?;
                store
                    .store_refresh_token_in(
                        transaction,
                        &refresh_token_id,
                        session.id,
                        &refresh_token_hash,
                        service
                            .refresh_token_expires_at(session.last_seen_at, session.last_seen_at)?,
                    )
                    .await?;

                let event = insert_event_log_row_tx(
                    transaction,
                    SESSION_STARTED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(SessionStarted {
                        viewer: stored_user.user.clone(),
                        session: session.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "sign_in".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: AuditActorRef::authenticated(
                            stored_user.user.id,
                            Some(session.id),
                            Some(session.device_id),
                            stored_user.user.role,
                            command.request_is_remote,
                        ),
                        resource: Some(AuditResourceRef {
                            kind: "session".to_string(),
                            id: session.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "authentication_method": "local_password",
                        }),
                    },
                )
                .await?;
                IdentityStore::activate_profile_in(transaction, stored_user.user.id, session.device_id, Some(pin_revision)).await?;
                Ok(Ok(SignInActionCommit {
                    session,
                    token_bundle,
                    primary_event: event,
                }))
            })
        })??;

        self.set_cached_password_credential(stored_user.user.id, password_credential)?;
        let actor = self.actor_for_session(
            stored_user,
            commit.session.clone(),
            command.request_is_remote,
        )?;
        Ok(ActionCommit::new(
            AuthenticatedActor {
                session: self.authenticated_session(&actor, commit.token_bundle)?,
                actor,
            },
            commit.primary_event,
        ))
    }

    pub fn refresh_session(&self, command: RefreshSessionCommand) -> Result<AuthenticatedActor> { self.refresh_session_with_pin(command,None) }
    pub fn refresh_session_with_pin(&self, command: RefreshSessionCommand, pin: Option<&str>) -> Result<AuthenticatedActor> {
        let token_id = refresh_token_id(&command.refresh_token)?;
        let stored_refresh = self
            .store
            .load_refresh_token(&token_id)?
            .ok_or(IdentityAuthError::InvalidRefreshToken)?;
        if stored_refresh.revoked || stored_refresh.expires_at < TimestampMs::now() {
            return Err(IdentityAuthError::RefreshTokenRevokedOrExpired.into());
        }
        verify_refresh_token(&command.refresh_token, &stored_refresh.token_hash)
            .map_err(|_| IdentityAuthError::InvalidRefreshToken)?;

        let stored_session = self
            .store
            .load_session(stored_refresh.session_id)?
            .ok_or_else(|| anyhow!("session not found"))?;
        let stored_user = self
            .store
            .find_user_by_id(stored_session.user_id)?
            .ok_or_else(|| anyhow!("user not found"))?;
        self.ensure_refresh_allowed(
            &stored_user,
            stored_session.summary.clone(),
            command.request_is_remote,
        )?;
        let (pin_revision, activate_profile) = match self.store.unlocked_profile_revision(stored_user.user.id,stored_session.summary.device_id)? {
            Some(revision) => (revision, !self.store.profile_settings(stored_user.user.id)?.pin_enabled),
            None => (self.store.verify_profile_pin(stored_user.user.id,pin)?, true),
        };

        let refreshed_at = TimestampMs::now();
        let refresh_expires_at =
            self.refresh_token_expires_at(stored_session.created_at, refreshed_at)?;
        let refreshed_session = SessionSummary {
            last_seen_at: refreshed_at,
            ..stored_session.summary
        };
        let token_bundle = self.issue_token_bundle(&stored_user.user, &refreshed_session)?;
        let (new_token_id, new_token_hash) = refresh_token_hash(&token_bundle.refresh_token)?;
        self.store.rotate_refresh_token(
            &stored_refresh.token_id,
            &new_token_id,
            refreshed_session.id,
            &new_token_hash,
            refresh_expires_at,
        )?;

        if activate_profile { self.store.activate_profile(stored_user.user.id,refreshed_session.device_id,Some(pin_revision))?; }
        let actor =
            self.actor_for_session(stored_user, refreshed_session, command.request_is_remote)?;
        Ok(AuthenticatedActor {
            session: self.authenticated_session(&actor, token_bundle)?,
            actor,
        })
    }

    pub fn refresh_session_with_action(
        &self,
        action_context: &ActionContext,
        command: RefreshSessionCommand,
    ) -> Result<ActionCommit<AuthenticatedActor>> {
        self.refresh_session_with_pin_with_action(action_context,command,None)
    }
    pub fn refresh_session_with_pin_with_action(&self, action_context: &ActionContext, command: RefreshSessionCommand, pin: Option<&str>) -> Result<ActionCommit<AuthenticatedActor>> {
        let token_id = refresh_token_id(&command.refresh_token)?;
        let stored_refresh = self
            .store
            .load_refresh_token(&token_id)?
            .ok_or(IdentityAuthError::InvalidRefreshToken)?;
        if stored_refresh.revoked || stored_refresh.expires_at < TimestampMs::now() {
            return Err(IdentityAuthError::RefreshTokenRevokedOrExpired.into());
        }
        verify_refresh_token(&command.refresh_token, &stored_refresh.token_hash)
            .map_err(|_| IdentityAuthError::InvalidRefreshToken)?;

        let stored_session = self
            .store
            .load_session(stored_refresh.session_id)?
            .ok_or_else(|| anyhow!("session not found"))?;
        let stored_user = self
            .store
            .find_user_by_id(stored_session.user_id)?
            .ok_or_else(|| anyhow!("user not found"))?;
        self.ensure_refresh_allowed(
            &stored_user,
            stored_session.summary.clone(),
            command.request_is_remote,
        )?;
        let (pin_revision, activate_profile) = match self.store.unlocked_profile_revision(stored_user.user.id,stored_session.summary.device_id)? {
            Some(revision) => (revision, !self.store.profile_settings(stored_user.user.id)?.pin_enabled),
            None => (self.store.verify_profile_pin(stored_user.user.id,pin)?, true),
        };

        let refreshed_at = TimestampMs::now();
        let refresh_expires_at =
            self.refresh_token_expires_at(stored_session.created_at, refreshed_at)?;
        let refreshed_session = SessionSummary {
            last_seen_at: refreshed_at,
            ..stored_session.summary
        };
        let token_bundle = self.issue_token_bundle(&stored_user.user, &refreshed_session)?;
        let (new_token_id, new_token_hash) = refresh_token_hash(&token_bundle.refresh_token)?;

        let store = self.store.clone();
        let action_context = action_context.clone();
        let tx_stored_refresh = stored_refresh.clone();
        let tx_refreshed_session = refreshed_session.clone();
        let tx_stored_user = stored_user.clone();
        let tx_new_token_id = new_token_id.clone();
        let tx_new_token_hash = new_token_hash.clone();
        let tx_token_bundle = token_bundle.clone();
        let request_is_remote = command.request_is_remote;
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let stored_refresh = tx_stored_refresh.clone();
            let refreshed_session = tx_refreshed_session.clone();
            let stored_user = tx_stored_user.clone();
            let new_token_id = tx_new_token_id.clone();
            let new_token_hash = tx_new_token_hash.clone();
            let token_bundle = tx_token_bundle.clone();
            Box::pin(async move {
                if activate_profile {
                    IdentityStore::activate_profile_in(transaction,stored_user.user.id,refreshed_session.device_id,Some(pin_revision)).await?;
                }
                store
                    .rotate_refresh_token_in(
                        transaction,
                        &stored_refresh.token_id,
                        &new_token_id,
                        refreshed_session.id,
                        &new_token_hash,
                        refresh_expires_at,
                    )
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    SESSION_REFRESHED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(SessionRefreshed {
                        user_id: stored_user.user.id,
                        session: refreshed_session.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "refresh_session".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: AuditActorRef::authenticated(
                            stored_user.user.id,
                            Some(refreshed_session.id),
                            Some(refreshed_session.device_id),
                            stored_user.user.role,
                            request_is_remote,
                        ),
                        resource: Some(AuditResourceRef {
                            kind: "session".to_string(),
                            id: refreshed_session.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "authentication_method": "refresh_token",
                        }),
                    },
                )
                .await?;
                Ok((event, token_bundle))
            })
        })?;

        let actor =
            self.actor_for_session(stored_user, refreshed_session, command.request_is_remote)?;
        Ok(ActionCommit::new(
            AuthenticatedActor {
                session: self.authenticated_session(&actor, commit.1)?,
                actor,
            },
            commit.0,
        ))
    }

    pub fn authenticate_access_token(
        &self,
        token: &str,
        request_is_remote: bool,
    ) -> Result<ActorContext> {
        let signing_key = self.jwt_signing_key()?;

        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[JWT_ISSUER]);
        validation.set_audience(&[JWT_AUDIENCE]);
        let decoded = decode::<AccessTokenClaims>(
            token,
            &DecodingKey::from_secret(&signing_key),
            &validation,
        )?;
        let claims = decoded.claims;
        let user_id = UserId::from_str(&claims.sub)?;
        let session_id = SessionId::from_str(&claims.sid)?;
        let stored_session = self
            .store
            .load_session(session_id)?
            .ok_or_else(|| anyhow!("session not found"))?;
        let stored_user = self
            .store
            .find_user_by_id(user_id)?
            .ok_or_else(|| anyhow!("user not found"))?;
        let password_credential = self
            .cached_or_stored_password_credential(user_id)?
            .ok_or_else(|| anyhow!("password hash not found"))?;
        self.ensure_existing_session_allowed(
            &stored_user,
            stored_session.summary.clone(),
            request_is_remote,
        )?;
        self.ensure_access_token_is_current(&claims, &password_credential)?;
        self.actor_for_session(stored_user, stored_session.summary, request_is_remote)
    }

    /// Revalidate a short-lived local media grant against current session and policy.
    pub(crate) fn actor_for_active_session(&self, session_id: SessionId, request_is_remote: bool) -> Result<ActorContext> {
        let session = self.store.load_session(session_id)?.ok_or_else(|| anyhow!("Session not found"))?;
        let user = self.store.find_user_by_id(session.user_id)?.ok_or_else(|| anyhow!("Account not found"))?;
        self.ensure_existing_session_allowed(&user, session.summary.clone(), request_is_remote)?;
        self.actor_for_session(user, session.summary, request_is_remote)
    }

    pub fn sign_out(&self, session_id: SessionId) -> Result<()> {
        self.store.revoke_session(session_id)
    }

    pub fn sign_out_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        session: SessionSummary,
    ) -> Result<ActionCommit<()>> {
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let session = session.clone();
            Box::pin(async move {
                store.revoke_session_in(transaction, session.id).await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    SESSION_REVOKED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(SessionRevoked {
                        user_id: session.user_id,
                        session_id: session.id,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "sign_out".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "session".to_string(),
                            id: session.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "authentication_method": tokens::authentication_method_to_label(
                                session.authentication_method
                            ),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new((), event))
            })
        })?;
        Ok(commit)
    }

    /// The session a refresh token belongs to, for ending it. Unlike a refresh this
    /// needs no account PIN: whoever holds the token may always give it up.
    pub fn session_for_refresh_token(&self, refresh_token: &str) -> Result<Option<SessionSummary>> {
        let Ok(token_id) = refresh_token_id(refresh_token) else {
            return Ok(None);
        };
        let Some(stored) = self.store.load_refresh_token(&token_id)? else {
            return Ok(None);
        };
        if verify_refresh_token(refresh_token, &stored.token_hash).is_err() {
            return Ok(None);
        }
        Ok(self
            .find_session(stored.session_id)?
            .filter(|session| !session.revoked))
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionSummary>> {
        Ok(self
            .store
            .list_sessions()?
            .into_iter()
            .map(|session| session.summary)
            .collect())
    }

    pub fn list_sessions_for_user(&self, user_id: UserId) -> Result<Vec<SessionSummary>> {
        Ok(self
            .store
            .list_sessions_for_user(user_id)?
            .into_iter()
            .map(|session| session.summary)
            .collect())
    }

    pub fn find_session(&self, session_id: SessionId) -> Result<Option<SessionSummary>> {
        Ok(self
            .store
            .load_session(session_id)?
            .map(|session| session.summary))
    }

    pub fn grant_global_entitlement(&self, command: GrantGlobalEntitlementCommand) -> Result<()> {
        ensure_supported_global_entitlement(command.entitlement)?;
        self.store
            .grant_global_entitlement(command.user_id, command.entitlement)
    }

    pub fn grant_global_entitlement_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: GrantGlobalEntitlementCommand,
    ) -> Result<ActionCommit<()>> {
        ensure_supported_global_entitlement(command.entitlement)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                store
                    .grant_global_entitlement_in(transaction, command.user_id, command.entitlement)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    GLOBAL_ENTITLEMENT_GRANTED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(GlobalEntitlementGranted {
                        user_id: command.user_id,
                        entitlement: command.entitlement,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "grant_global_entitlement".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "server".to_string(),
                            id: "volt".to_string(),
                        }),
                        target: Some(AuditTargetRef {
                            kind: "user".to_string(),
                            id: command.user_id.to_string(),
                        }),
                        summary_json: json!({
                            "entitlement": command.entitlement.as_str(),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new((), event))
            })
        })
    }

    pub fn grant_scoped_entitlement(&self, command: GrantScopedEntitlementCommand) -> Result<()> {
        self.store.grant_scoped_entitlement(&command)
    }

    pub fn grant_scoped_entitlement_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: GrantScopedEntitlementCommand,
    ) -> Result<ActionCommit<()>> {
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                store
                    .grant_scoped_entitlement_in(transaction, &command)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    SCOPED_ENTITLEMENT_GRANTED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(ScopedEntitlementGranted {
                        user_id: command.user_id,
                        resource_id: command.resource_id.clone(),
                        entitlement: match &command.entitlement {
                            ScopedEntitlement::Library(value) => {
                                ScopedEntitlementValue::Library(*value)
                            }
                            ScopedEntitlement::Device(value) => {
                                ScopedEntitlementValue::Device(*value)
                            }
                            ScopedEntitlement::Session(value) => {
                                ScopedEntitlementValue::Session(*value)
                            }
                        },
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "grant_scoped_entitlement".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: match command.resource_kind {
                                volt_model::identity::access::ScopedResourceKind::Library => {
                                    "library"
                                }
                                volt_model::identity::access::ScopedResourceKind::Device => {
                                    "device"
                                }
                                volt_model::identity::access::ScopedResourceKind::Session => {
                                    "session"
                                }
                            }
                            .to_string(),
                            id: command.resource_id.clone(),
                        }),
                        target: Some(AuditTargetRef {
                            kind: "user".to_string(),
                            id: command.user_id.to_string(),
                        }),
                        summary_json: json!({
                            "entitlement": command.entitlement.as_str(),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new((), event))
            })
        })
    }

    pub fn set_user_display_name(
        &self,
        command: UpdateUserDisplayNameCommand,
    ) -> Result<UserAccount> {
        let mut stored = self.required_user(command.user_id)?;
        stored.user.display_name = normalize_non_empty(&command.display_name, "display name")?;
        self.store
            .update_user_display_name(command.user_id, &stored.user.display_name)?;
        Ok(stored.account())
    }

    pub fn set_user_display_name_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateUserDisplayNameCommand,
    ) -> Result<ActionCommit<UserAccount>> {
        let mut stored = self.required_user(command.user_id)?;
        stored.user.display_name = normalize_non_empty(&command.display_name, "display name")?;
        let account = stored.account();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = stored.user.clone();
        let tx_account = account.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let user = tx_user.clone();
            let account = tx_account.clone();
            Box::pin(async move {
                store
                    .update_user_display_name_in(transaction, user.id, &user.display_name)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserUpdated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_display_name".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "username": user.username,
                            "display_name": user.display_name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(account, event))
            })
        })
    }

    pub fn set_user_name(&self, command: UpdateUserNameCommand) -> Result<UserAccount> {
        let mut stored = self.required_user(command.user_id)?;
        stored.user.username = normalize_non_empty(&command.username, "username")?;
        self.store
            .update_user_name(command.user_id, &stored.user.username)?;
        Ok(stored.account())
    }

    pub fn set_user_name_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: UpdateUserNameCommand,
    ) -> Result<ActionCommit<UserAccount>> {
        let mut stored = self.required_user(command.user_id)?;
        let username = validate_username(&command.username)?;
        if self
            .store
            .find_user_by_username(&username)?
            .is_some_and(|(other, _)| other.user.id != command.user_id)
        {
            return Err(AccountValidationError::UsernameTaken.into());
        }
        stored.user.username = username;
        let account = stored.account();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = stored.user.clone();
        let tx_account = account.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let user = tx_user.clone();
            let account = tx_account.clone();
            Box::pin(async move {
                store
                    .update_user_name_in(transaction, user.id, &user.username)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserUpdated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_name".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "username": user.username,
                            "display_name": user.display_name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(account, event))
            })
        })
    }

    pub fn set_user_role(&self, command: SetUserRoleCommand) -> Result<UserAccount> {
        let mut stored = self.required_user(command.user_id)?;
        let next_role: Role = command.role.into();

        stored.user.role = next_role;
        let store = self.store.clone();
        let user_id = command.user_id;
        let updated = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            Box::pin(async move {
                store
                    .update_user_role_guarding_last_admin_in(transaction, user_id, next_role)
                    .await
            })
        })?;
        if !updated {
            return Err(AdminGuardError::LastAdmin.into());
        }
        Ok(stored.account())
    }

    pub fn set_user_role_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: SetUserRoleCommand,
    ) -> Result<ActionCommit<UserAccount>> {
        let mut stored = self.required_user(command.user_id)?;
        let previous_role = stored.user.role;
        let next_role: Role = command.role.into();

        stored.user.role = next_role;
        let account = stored.account();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = stored.user.clone();
        let tx_account = account.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let user = tx_user.clone();
            let account = tx_account.clone();
            Box::pin(async move {
                if !store
                    .update_user_role_guarding_last_admin_in(transaction, user.id, next_role)
                    .await?
                {
                    return Err(AdminGuardError::LastAdmin.into());
                }
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserUpdated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_role".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "previous_role": previous_role.as_str(),
                            "next_role": next_role.as_str(),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(account, event))
            })
        })
    }

    pub fn set_user_disabled(&self, command: SetUserDisabledCommand) -> Result<(UserAccount, u32)> {
        let mut stored = self.required_user(command.user_id)?;
        let store = self.store.clone();
        let user_id = command.user_id;
        let disabled = command.disabled;
        let revoked_session_count = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            Box::pin(async move {
                if !store
                    .update_user_disabled_guarding_last_admin_in(transaction, user_id, disabled)
                    .await?
                {
                    return Err(AdminGuardError::LastAdmin.into());
                }

                if disabled {
                    store
                        .revoke_sessions_for_user_in(transaction, user_id, None)
                        .await
                } else {
                    Ok(0)
                }
            })
        })?;
        stored.user.disabled = command.disabled;
        Ok((stored.account(), revoked_session_count))
    }

    pub fn set_user_disabled_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: SetUserDisabledCommand,
    ) -> Result<ActionCommit<UserAccount>> {
        let mut stored = self.required_user(command.user_id)?;
        stored.user.disabled = command.disabled;
        let account = stored.account();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = stored.user.clone();
        let tx_account = account.clone();
        let disabled = command.disabled;
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let user = tx_user.clone();
            let account = tx_account.clone();
            Box::pin(async move {
                if !store
                    .update_user_disabled_guarding_last_admin_in(transaction, user.id, disabled)
                    .await?
                {
                    return Err(AdminGuardError::LastAdmin.into());
                }
                let revoked_session_count = if disabled {
                    store
                        .revoke_sessions_for_user_in(transaction, user.id, None)
                        .await?
                } else {
                    0
                };
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserUpdated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_disabled".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "disabled": disabled,
                            "revoked_session_count": revoked_session_count,
                        }),
                    },
                )
                .await?;
                let secondary_events = if disabled {
                    vec![
                        insert_event_log_row_tx(
                            transaction,
                            USER_SESSIONS_REVOKED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(UserSessionsRevoked {
                                user_id: user.id,
                                revoked_session_count,
                                except_session_id: None,
                            })?,
                        )
                        .await?,
                    ]
                } else {
                    Vec::new()
                };
                Ok(ActionCommit::new(account, event).with_secondary_events(secondary_events))
            })
        })
    }

    pub fn set_user_policy(&self, command: SetUserPolicyCommand) -> Result<UserAccount> {
        let mut stored = self.required_user(command.user_id)?;
        self.store
            .update_user_policy(command.user_id, &command.policy)?;
        stored.policy = command.policy;
        Ok(stored.account())
    }

    pub fn set_user_policy_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: SetUserPolicyCommand,
    ) -> Result<ActionCommit<UserAccount>> {
        let mut stored = self.required_user(command.user_id)?;
        stored.policy = command.policy.clone();
        let account = stored.account();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let user_id = command.user_id;
        let tx_policy = command.policy.clone();
        let tx_user = stored.user.clone();
        let tx_account = account.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let policy = tx_policy.clone();
            let user = tx_user.clone();
            let account = tx_account.clone();
            Box::pin(async move {
                store
                    .update_user_policy_in(transaction, user_id, &policy)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_POLICY_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserPolicyUpdated {
                        user_id,
                        policy: policy.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_policy".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::to_value(&policy)?,
                    },
                )
                .await?;
                Ok(ActionCommit::new(account, event))
            })
        })
    }

    pub fn delete_user(&self, command: DeleteUserCommand) -> Result<Option<UserProfile>> {
        let Some(stored) = self.store.find_user_by_id(command.user_id)? else {
            return Ok(None);
        };
        if self.store.delete_user(command.user_id)? {
            self.invalidate_cached_password_credential(command.user_id)?;
            Ok(Some(stored.user))
        } else {
            Ok(None)
        }
    }

    pub fn delete_user_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: DeleteUserCommand,
    ) -> Result<Option<ActionCommit<UserProfile>>> {
        let Some(stored) = self.store.find_user_by_id(command.user_id)? else {
            return Ok(None);
        };
        let user = stored.user;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_user = user.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let user = tx_user.clone();
            Box::pin(async move {
                if !store.delete_user_in(transaction, command.user_id).await? {
                    return Ok(None);
                }
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_DELETED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserDeleted { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "delete_user".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::to_value(&user)?,
                    },
                )
                .await?;
                Ok(Some(ActionCommit::new(user, event)))
            })
        })?;
        if commit.is_some() {
            self.invalidate_cached_password_credential(command.user_id)?;
        }
        Ok(commit)
    }

    pub fn change_my_password(
        &self,
        actor: &ActorContext,
        command: ChangeMyPasswordCommand,
    ) -> Result<PasswordChangeOutcome> {
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required"))?;
        let current_session = actor
            .session
            .clone()
            .ok_or_else(|| anyhow!("authenticated session required"))?;
        let stored_user = self.required_user(user_id)?;
        let current_credential = self
            .cached_or_stored_password_credential(user_id)?
            .ok_or_else(|| anyhow!("password hash not found"))?;
        verify_secret(&command.current_password, &current_credential.password_hash)
            .map_err(|_| anyhow!("Invalid current password."))?;
        let stored_session = self
            .store
            .load_session(current_session.id)?
            .ok_or_else(|| anyhow!("session not found"))?;

        let new_password = normalize_non_empty(&command.new_password, "new password")?;
        check_new_password(&new_password, &stored_user.user.username)?;
        let new_hash = hash_secret(&new_password)?;
        self.store.update_password(user_id, &new_hash)?;
        self.invalidate_cached_password_credential(user_id)?;
        self.refresh_cached_password_credential(user_id)?;

        let revoked_session_count = self
            .store
            .revoke_sessions_for_user(user_id, Some(current_session.id))?;
        let token_bundle = self.issue_token_bundle(&stored_user.user, &current_session)?;
        let (refresh_token_id, refresh_token_hash) =
            refresh_token_hash(&token_bundle.refresh_token)?;
        self.store.replace_refresh_tokens_for_session(
            current_session.id,
            &refresh_token_id,
            &refresh_token_hash,
            self.refresh_token_expires_at(stored_session.created_at, TimestampMs::now())?,
        )?;

        let (access_token, access_token_expires_at) =
            self.issue_access_token(&stored_user.user, &current_session)?;
        let refreshed_session = SessionSummary {
            last_seen_at: TimestampMs::now(),
            ..current_session
        };
        let refreshed_actor =
            self.actor_for_session(stored_user, refreshed_session, command.request_is_remote)?;
        Ok(PasswordChangeOutcome {
            authenticated: self.authenticated_session(
                &refreshed_actor,
                TokenBundle {
                    access_token,
                    refresh_token: token_bundle.refresh_token,
                    access_token_expires_at,
                },
            )?,
            revoked_session_count,
        })
    }

    pub fn change_my_password_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: ChangeMyPasswordCommand,
    ) -> Result<ActionCommit<PasswordChangeOutcome>> {
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required"))?;
        let current_session = actor
            .session
            .clone()
            .ok_or_else(|| anyhow!("authenticated session required"))?;
        let stored_user = self.required_user(user_id)?;
        let current_credential = self
            .cached_or_stored_password_credential(user_id)?
            .ok_or_else(|| anyhow!("password hash not found"))?;
        verify_secret(&command.current_password, &current_credential.password_hash)
            .map_err(|_| anyhow!("Invalid current password."))?;
        let stored_session = self
            .store
            .load_session(current_session.id)?
            .ok_or_else(|| anyhow!("session not found"))?;

        let new_password = normalize_non_empty(&command.new_password, "new password")?;
        check_new_password(&new_password, &stored_user.user.username)?;
        let new_hash = hash_secret(&new_password)?;
        let token_bundle = self.issue_token_bundle(&stored_user.user, &current_session)?;
        let (refresh_token_id, refresh_token_hash) =
            refresh_token_hash(&token_bundle.refresh_token)?;
        let refresh_expires_at =
            self.refresh_token_expires_at(stored_session.created_at, TimestampMs::now())?;
        let audit_actor = AuditActorRef::from_actor(actor);

        let (primary_event, secondary_events, revoked_session_count) = {
            let store = self.store.clone();
            let action_context = action_context.clone();
            let current_session = current_session.clone();
            let new_hash = new_hash.clone();
            let refresh_token_id = refresh_token_id.clone();
            let refresh_token_hash = refresh_token_hash.clone();
            self.store.with_transaction(move |transaction| {
                let store = store.clone();
                let action_context = action_context.clone();
                let current_session = current_session.clone();
                let new_hash = new_hash.clone();
                let refresh_token_id = refresh_token_id.clone();
                let refresh_token_hash = refresh_token_hash.clone();
                let audit_actor = audit_actor.clone();
                Box::pin(async move {
                    store
                        .update_password_in(transaction, user_id, &new_hash)
                        .await?;
                    let revoked_session_count = store
                        .revoke_sessions_for_user_in(transaction, user_id, Some(current_session.id))
                        .await?;
                    store
                        .replace_refresh_tokens_for_session_in(
                            transaction,
                            current_session.id,
                            &refresh_token_id,
                            &refresh_token_hash,
                            refresh_expires_at,
                        )
                        .await?;
                    let password_event = insert_event_log_row_tx(
                        transaction,
                        PASSWORD_CHANGED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(PasswordChanged { user_id })?,
                    )
                    .await?;
                    insert_audit_log_row_tx(
                        transaction,
                        &password_event,
                        &AuditInsertRow {
                            category: AuditCategory::Security,
                            action: "change_my_password".to_string(),
                            outcome: AuditOutcome::Succeeded,
                            origin: action_context.origin,
                            actor: audit_actor,
                            resource: Some(AuditResourceRef {
                                kind: "user".to_string(),
                                id: user_id.to_string(),
                            }),
                            target: None,
                            summary_json: json!({
                                "self_service": true,
                                "revoked_session_count": revoked_session_count,
                            }),
                        },
                    )
                    .await?;
                    let secondary_events = vec![
                        insert_event_log_row_tx(
                            transaction,
                            USER_SESSIONS_REVOKED_TOPIC.to_string(),
                            Some(action_context.correlation_id),
                            serde_json::to_value(UserSessionsRevoked {
                                user_id,
                                revoked_session_count,
                                except_session_id: Some(current_session.id),
                            })?,
                        )
                        .await?,
                    ];
                    Ok((password_event, secondary_events, revoked_session_count))
                })
            })
        }?;

        self.invalidate_cached_password_credential(user_id)?;
        self.refresh_cached_password_credential(user_id)?;

        let (access_token, access_token_expires_at) =
            self.issue_access_token(&stored_user.user, &current_session)?;
        let refreshed_session = SessionSummary {
            last_seen_at: TimestampMs::now(),
            ..current_session
        };
        let refreshed_actor =
            self.actor_for_session(stored_user, refreshed_session, command.request_is_remote)?;
        Ok(ActionCommit {
            value: PasswordChangeOutcome {
                authenticated: self.authenticated_session(
                    &refreshed_actor,
                    TokenBundle {
                        access_token,
                        refresh_token: token_bundle.refresh_token,
                        access_token_expires_at,
                    },
                )?,
                revoked_session_count,
            },
            primary_event,
            secondary_events,
        })
    }

    pub fn set_user_password(&self, command: SetUserPasswordCommand) -> Result<u32> {
        let user = self.required_user(command.user_id)?.user;
        let password = normalize_non_empty(&command.new_password, "new password")?;
        check_new_password(&password, &user.username)?;
        let password_hash = hash_secret(&password)?;
        self.store
            .update_password(command.user_id, &password_hash)?;
        self.invalidate_cached_password_credential(command.user_id)?;
        self.refresh_cached_password_credential(command.user_id)?;
        let revoked_session_count = self.store.revoke_sessions_for_user(command.user_id, None)?;
        Ok(revoked_session_count)
    }

    pub fn set_user_password_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: SetUserPasswordCommand,
    ) -> Result<ActionCommit<u32>> {
        self.reset_password_with_action(action_context, audit_actor, command, false, false)
    }

    pub(crate) fn reset_password_with_action(&self, action_context: &ActionContext, audit_actor: AuditActorRef,
        command: SetUserPasswordCommand, must_change: bool, protect_owner: bool) -> Result<ActionCommit<u32>> {
        let user = self.required_user(command.user_id)?.user;
        let password = normalize_non_empty(&command.new_password, "new password")?;
        check_new_password(&password, &user.username)?;
        let password_hash = hash_secret(&password)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let tx_command = command.clone();
        let tx_password_hash = password_hash.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = tx_command.clone();
            let password_hash = tx_password_hash.clone();
            Box::pin(async move {
                if protect_owner { super::persistence::protect_owner(transaction, command.user_id).await?; }
                store.update_password_in(transaction, command.user_id, &password_hash).await?;
                if must_change {
                    use crate::persistence::sql::runtime::SqlArg;
                    transaction.execute("UPDATE password_credentials SET must_change=1 WHERE user_id={}", &[SqlArg::Text(command.user_id.to_string())]).await?;
                }
                let revoked_session_count = store
                    .revoke_sessions_for_user_in(transaction, command.user_id, None)
                    .await?;
                let password_event = insert_event_log_row_tx(
                    transaction,
                    PASSWORD_CHANGED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(PasswordChanged {
                        user_id: command.user_id,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &password_event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "set_user_password".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: command.user_id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "self_service": false,
                            "must_change_on_sign_in": must_change,
                            "revoked_session_count": revoked_session_count,
                        }),
                    },
                )
                .await?;
                let secondary_events = vec![
                    insert_event_log_row_tx(
                        transaction,
                        USER_SESSIONS_REVOKED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(UserSessionsRevoked {
                            user_id: command.user_id,
                            revoked_session_count,
                            except_session_id: None,
                        })?,
                    )
                    .await?,
                ];
                Ok(ActionCommit::new(revoked_session_count, password_event)
                    .with_secondary_events(secondary_events))
            })
        })?;
        self.invalidate_cached_password_credential(command.user_id)?;
        self.refresh_cached_password_credential(command.user_id)?;
        Ok(commit)
    }

    pub fn revoke_user_sessions(
        &self,
        user_id: UserId,
        except_session_id: Option<SessionId>,
    ) -> Result<u32> {
        self.required_user(user_id)?;
        self.store
            .revoke_sessions_for_user(user_id, except_session_id)
    }

    pub fn revoke_user_sessions_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        except_session_id: Option<SessionId>,
    ) -> Result<ActionCommit<u32>> {
        self.required_user(user_id)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        self.store.with_transaction(move |transaction| {
            let store = store.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                let revoked_session_count = store
                    .revoke_sessions_for_user_in(transaction, user_id, except_session_id)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_SESSIONS_REVOKED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserSessionsRevoked {
                        user_id,
                        revoked_session_count,
                        except_session_id,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "revoke_user_sessions".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user_id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "revoked_session_count": revoked_session_count,
                            "except_session_id": except_session_id.map(|id| id.to_string()),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(revoked_session_count, event))
            })
        })
    }

    pub fn change_password(&self, user_id: UserId, password: &str) -> Result<()> {
        check_new_password(password, &self.required_user(user_id)?.user.username)?;
        let password_hash = hash_secret(password)?;
        self.store.update_password(user_id, &password_hash)?;
        self.invalidate_cached_password_credential(user_id)?;
        self.refresh_cached_password_credential(user_id)?;
        Ok(())
    }

    pub fn record_sign_in_failed(
        &self,
        action_context: &ActionContext,
        attempted_username: &str,
        reason_code: &str,
    ) -> Result<EventEnvelope> {
        let action_context = action_context.clone();
        let attempted_username = attempted_username.to_string();
        let reason_code = reason_code.to_string();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let attempted_username = attempted_username.clone();
            let reason_code = reason_code.clone();
            Box::pin(async move {
                let event = insert_event_log_row_tx(
                    transaction,
                    SIGN_IN_FAILED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(SignInFailed {
                        attempted_username: attempted_username.clone(),
                        reason_code: reason_code.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "sign_in_failed".to_string(),
                        outcome: AuditOutcome::Failed,
                        origin: action_context.origin,
                        actor: AuditActorRef::anonymous(action_context.request_is_remote),
                        resource: None,
                        target: None,
                        summary_json: json!({
                            "reason_code": reason_code,
                            "attempted_username": attempted_username,
                        }),
                    },
                )
                .await?;
                Ok(event)
            })
        })
    }

    pub fn record_refresh_failed(
        &self,
        action_context: &ActionContext,
        reason_code: &str,
    ) -> Result<EventEnvelope> {
        let action_context = action_context.clone();
        let reason_code = reason_code.to_string();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let reason_code = reason_code.clone();
            Box::pin(async move {
                let event = insert_event_log_row_tx(
                    transaction,
                    REFRESH_FAILED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(RefreshFailed {
                        reason_code: reason_code.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "refresh_failed".to_string(),
                        outcome: AuditOutcome::Failed,
                        origin: action_context.origin,
                        actor: AuditActorRef::anonymous(action_context.request_is_remote),
                        resource: None,
                        target: None,
                        summary_json: json!({
                            "reason_code": reason_code,
                        }),
                    },
                )
                .await?;
                Ok(event)
            })
        })
    }

    pub fn actor_for_session(
        &self,
        stored_user: StoredUser,
        session: SessionSummary,
        request_is_remote: bool,
    ) -> Result<ActorContext> {
        if self.store.unlocked_profile_revision(stored_user.user.id,session.device_id)?.is_none() { return Err(ProfileError::PinRequired.into()); }
        self.build_actor(stored_user, session, request_is_remote)
    }

    /// Every enabled account, as if it were signed in at home on a device of its own.
    /// For work the server does on someone's behalf, never for a request.
    pub(crate) fn background_actors(&self) -> Result<Vec<ActorContext>> {
        self.store
            .list_users()?
            .into_iter()
            .filter(|stored| !stored.user.disabled)
            .map(|stored| self.background_actor(stored))
            .collect()
    }

    /// One account, as [`Self::background_actors`] gives it.
    pub(crate) fn background_actor_for(&self, user_id: UserId) -> Result<Option<ActorContext>> {
        self.store
            .find_user_by_id(user_id)?
            .filter(|stored| !stored.user.disabled)
            .map(|stored| self.background_actor(stored))
            .transpose()
    }

    fn background_actor(&self, stored: StoredUser) -> Result<ActorContext> {
        let session = SessionSummary {
            id: SessionId::new(),
            user_id: stored.user.id,
            device_id: volt_model::identity::ids::DeviceId::new(),
            authentication_method: AuthenticationMethod::LocalPassword,
            last_seen_at: TimestampMs::now(),
            revoked: false,
        };
        self.build_actor(stored, session, false)
    }

    fn build_actor(
        &self,
        stored_user: StoredUser,
        session: SessionSummary,
        request_is_remote: bool,
    ) -> Result<ActorContext> {
        let global_entitlements = implicit_and_persisted_entitlements(
            stored_user.user.role,
            self.store.list_global_entitlements(stored_user.user.id)?,
        );
        let (library_entitlements, mut device_entitlements, mut session_entitlements) =
            self.store.list_scoped_entitlements(stored_user.user.id)?;

        device_entitlements
            .entry(session.device_id)
            .or_default()
            .push(DeviceAction::Use);
        session_entitlements
            .entry(session.id)
            .or_default()
            .extend([SessionAction::View, SessionAction::Control]);

        let user = stored_user.user.clone();
        Ok(ActorContext {
            user: Some(user.clone()),
            session: Some(session),
            role: user.role,
            global_entitlements,
            library_entitlements,
            device_entitlements,
            session_entitlements,
            request_is_remote,
            remote_access_allowed: stored_user.policy.remote_access_allowed,
            playback_allowed: stored_user.policy.playback_allowed,
            download_allowed: stored_user.policy.download_allowed,
            transcoding_allowed: stored_user.policy.transcoding_allowed,
            actor_disabled: user.disabled,
            active_session_count: self.store.active_session_count(user.id)?,
            max_active_sessions: stored_user.policy.max_active_sessions,
            is_system: false,
        })
    }
}

fn normalize_non_empty(value: &str, label: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("{label} cannot be empty");
    }
    Ok(trimmed.to_string())
}

fn validate_username(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_USERNAME_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(AccountValidationError::InvalidUsername.into());
    }
    Ok(trimmed.to_string())
}

fn implicit_and_persisted_entitlements(
    role: Role,
    mut persisted: Vec<GlobalEntitlement>,
) -> Vec<GlobalEntitlement> {
    match role {
        Role::Anonymous | Role::User => {}
        Role::Operator => {
            persisted.extend([
                GlobalEntitlement::OperationsRead,
                GlobalEntitlement::OperationsManage,
                GlobalEntitlement::BackupsManage,
                GlobalEntitlement::ServerLifecycleManage,
            ]);
        }
        Role::Admin => {
            persisted = GlobalEntitlement::all();
        }
    }

    persisted.retain(|entitlement| entitlement.is_supported());
    persisted.sort_by_key(|entitlement| entitlement.as_str());
    persisted.dedup();
    persisted
}

fn ensure_supported_global_entitlement(entitlement: GlobalEntitlement) -> Result<()> {
    if entitlement.is_supported() {
        return Ok(());
    }

    bail!(
        "global entitlement {} is not supported by authorization yet",
        entitlement.as_str()
    )
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
