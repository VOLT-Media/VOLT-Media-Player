use std::str::FromStr;

use anyhow::{Context, Result, anyhow, bail};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use volt_model::common::time::TimestampMs;
use volt_model::devices::capability::{DeviceCapability, DeviceClientCapabilities};
use volt_model::devices::device::DeviceProfile;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::{
    DeviceAction, GlobalEntitlement, LibraryAction, Role, ScopedResourceKind, SessionAction,
};
use volt_model::identity::ids::{DeviceId, LibraryId, SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{AuthenticationMethod, SessionSummary};
use volt_model::identity::user::UserProfile;

use crate::identity::model::{
    AdminGuardError, DeviceRegistration, GrantScopedEntitlementCommand, IdentityAuthError,
    PasswordCredentialRecord, RefreshTokenRecord, StoredSession, StoredUser, session_summary,
};
use crate::persistence::event_store::insert_event_log_row_tx;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

#[derive(Clone)]
pub(crate) struct VerifiedAccount {
    pub user_id: UserId,
    pub session_id: SessionId,
    pub password_hash: String,
}

#[derive(Clone)]
pub struct IdentityStore {
    pub(crate) datastore: StoreDatastore,
}

impl std::fmt::Debug for IdentityStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IdentityStore")
            .finish_non_exhaustive()
    }
}

pub type ScopedGrants = (
    std::collections::HashMap<LibraryId, Vec<LibraryAction>>,
    std::collections::HashMap<DeviceId, Vec<DeviceAction>>,
    std::collections::HashMap<SessionId, Vec<SessionAction>>,
);

const JWT_ACCESS_SIGNING_SEED_NAME: &str = "jwt_access_signing_seed";

impl IdentityStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn datastore(&self) -> StoreDatastore {
        self.datastore.clone()
    }

    pub(crate) fn with_transaction<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "identity_transaction", f).await
        })
    }

    pub fn append_event<T: Serialize>(&self, topic: &str, payload: &T) -> Result<EventEnvelope> {
        let topic = topic.to_string();
        let payload_value = serde_json::to_value(payload)?;
        self.with_transaction(move |tx| {
            let topic = topic.clone();
            let payload_value = payload_value.clone();
            Box::pin(async move { insert_event_log_row_tx(tx, topic, None, payload_value).await })
        })
    }

    pub fn list_users(&self) -> Result<Vec<StoredUser>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            fetch_users(
                datastore.read_exec(),
                "
                SELECT u.user_id, u.username, u.display_name, u.role, u.disabled,
                       p.remote_access_allowed, p.playback_allowed, p.download_allowed,
                       p.transcoding_allowed, p.max_active_sessions
                  FROM users u
                  JOIN user_policies p ON p.user_id = u.user_id
                 ORDER BY u.username ASC
                ",
                &[],
            )
            .await
        })
    }

    /// Finds an account by username. Phone keyboards capitalise the first letter,
    /// so when nothing matches exactly, a single account that differs only in
    /// letter case is accepted.
    pub fn find_user_by_username(
        &self,
        username: &str,
    ) -> Result<Option<(StoredUser, PasswordCredentialRecord)>> {
        if let Some(found) = self.find_user_by_exact_username(username)? {
            return Ok(Some(found));
        }
        let folded = username.to_lowercase();
        let mut matches = self
            .list_users()?
            .into_iter()
            .filter(|stored| stored.user.username.to_lowercase() == folded);
        match (matches.next(), matches.next()) {
            (Some(only), None) => self.find_user_by_exact_username(&only.user.username),
            _ => Ok(None),
        }
    }

    fn find_user_by_exact_username(
        &self,
        username: &str,
    ) -> Result<Option<(StoredUser, PasswordCredentialRecord)>> {
        let username = username.to_string();
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT u.user_id, u.username, u.display_name, u.role, u.disabled,
                       c.password_hash, c.updated_at_ms,
                       p.remote_access_allowed, p.playback_allowed, p.download_allowed,
                       p.transcoding_allowed, p.max_active_sessions
                  FROM users u
                  JOIN password_credentials c ON c.user_id = u.user_id
                  JOIN user_policies p ON p.user_id = u.user_id
                 WHERE u.username = {}
                ",
                &[SqlArg::Text(username)],
            )
            .await?
            .as_ref()
            .map(row_to_user_with_password)
            .transpose()
        })
    }

    pub(crate) fn must_change_password(&self, user: UserId) -> Result<bool> {
        let db = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(db.read_exec(), "SELECT must_change FROM password_credentials WHERE user_id={}", &[SqlArg::Text(user.to_string())]).await?;
            Ok(row.ok_or_else(|| anyhow!("Account credentials unavailable."))?.i64("must_change")? != 0)
        })
    }

    /// Whether the account can be signed in to with a password.
    pub(crate) fn has_password(&self, user: UserId) -> Result<bool> {
        let db = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                db.read_exec(),
                "SELECT has_password FROM password_credentials WHERE user_id = {}",
                &[SqlArg::Text(user.to_string())],
            )
            .await?;
            Ok(row.map(|row| row.i64("has_password")).transpose()?.unwrap_or(0) != 0)
        })
    }

    pub fn find_user_by_id(&self, user_id: UserId) -> Result<Option<StoredUser>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            fetch_optional_user(
                datastore.read_exec(),
                "
                SELECT u.user_id, u.username, u.display_name, u.role, u.disabled,
                       p.remote_access_allowed, p.playback_allowed, p.download_allowed,
                       p.transcoding_allowed, p.max_active_sessions
                  FROM users u
                  JOIN user_policies p ON p.user_id = u.user_id
                 WHERE u.user_id = {}
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await
        })
    }

    pub fn password_credential_for_user(
        &self,
        user_id: UserId,
    ) -> Result<Option<PasswordCredentialRecord>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT password_hash, updated_at_ms
                  FROM password_credentials
                 WHERE user_id = {}
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await?
            .as_ref()
            .map(row_to_password_credential)
            .transpose()
        })
    }

    pub fn jwt_signing_seed(&self) -> Result<String> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT secret_value FROM server_secrets WHERE secret_name = {}",
                &[SqlArg::Text(JWT_ACCESS_SIGNING_SEED_NAME.to_string())],
            )
            .await?
            .map(|row| row.text("secret_value"))
            .transpose()?
            .ok_or_else(|| anyhow!("JWT signing seed not found"))
        })
    }

    pub fn rotate_jwt_signing_seed(&self) -> Result<String> {
        self.with_transaction(|tx| Box::pin(async move { rotate_jwt_signing_seed_tx(tx).await }))
    }

    pub fn active_session_count(&self, user_id: UserId) -> Result<u32> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            count_query(
                datastore.read_exec(),
                "
                SELECT count(*) AS total_count
                  FROM sessions
                 WHERE user_id = {} AND revoked_at_ms IS NULL
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await
        })
    }

    /// How many other devices this account has used since `session` and is still
    /// signed in on.
    pub(crate) fn devices_used_since(&self, session: &SessionSummary) -> Result<u32> {
        let datastore = self.datastore.clone();
        let session = session.clone();
        wait_for_sql(async move {
            count_other_devices(
                datastore.read_exec(),
                session.user_id,
                session.device_id,
                Some(session.last_seen_at),
            )
            .await
        })
    }

    /// Whether the account has ever had a session on the device.
    pub(crate) fn has_signed_in_on(&self, user_id: UserId, client_device_id: &str) -> Result<bool> {
        let datastore = self.datastore.clone();
        let args = [
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(client_device_id.to_string()),
        ];
        wait_for_sql(async move {
            Ok(count_query(
                datastore.read_exec(),
                "
                SELECT count(*) AS total_count
                  FROM sessions s
                  JOIN devices d ON d.device_id = s.device_id
                 WHERE s.user_id = {} AND d.client_device_id = {}
                ",
                &args,
            )
            .await?
                > 0)
        })
    }

    /// The first account owns a fresh server until an authenticated owner transfers it.
    pub fn owner_user_id(&self) -> Result<Option<UserId>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT user_id FROM server_ownership WHERE singleton = 1 AND user_id IS NOT NULL
                ",
                &[],
            )
            .await?
            .map(|row| row.text("user_id").and_then(parse_user_id))
            .transpose()
        })
    }

    /// Revalidate the reauthenticated actor after acquiring the ownership write lock.
    pub(crate) async fn verify_owner_in(
        &self,
        tx: &mut SqlTx<'_>,
        owner: &VerifiedAccount,
    ) -> Result<()> {
        lock_ownership(tx).await?;
        let found = SqlRuntime::fetch_optional(
            SqlExec::Tx(tx),
            "
            SELECT o.user_id FROM server_ownership o
            JOIN users u ON u.user_id = o.user_id
            JOIN password_credentials p ON p.user_id = u.user_id
            JOIN sessions s ON s.user_id = u.user_id
            WHERE o.singleton = 1 AND o.user_id = {} AND u.role = 'admin' AND u.disabled = {}
              AND p.password_hash = {} AND s.session_id = {} AND s.revoked_at_ms IS NULL
        ",
            &[
                SqlArg::Text(owner.user_id.to_string()),
                SqlArg::Bool(false),
                SqlArg::Text(owner.password_hash.clone()),
                SqlArg::Text(owner.session_id.to_string()),
            ],
        )
        .await?;
        if found.is_none() {
            bail!("Account or session changed. Sign in again.");
        }
        Ok(())
    }

    /// Rechecks inside the transaction that the password and session just verified are
    /// still the account's own.
    pub(crate) async fn verify_account_in(
        &self,
        tx: &mut SqlTx<'_>,
        account: &VerifiedAccount,
    ) -> Result<()> {
        let found = SqlRuntime::fetch_optional(
            SqlExec::Tx(tx),
            "
            SELECT u.user_id FROM users u
            JOIN password_credentials p ON p.user_id = u.user_id
            JOIN sessions s ON s.user_id = u.user_id
            WHERE u.user_id = {} AND u.disabled = {}
              AND p.password_hash = {} AND s.session_id = {} AND s.revoked_at_ms IS NULL
        ",
            &[
                SqlArg::Text(account.user_id.to_string()),
                SqlArg::Bool(false),
                SqlArg::Text(account.password_hash.clone()),
                SqlArg::Text(account.session_id.to_string()),
            ],
        )
        .await?;
        if found.is_none() {
            bail!("Account or session changed. Sign in again.");
        }
        Ok(())
    }

    pub(crate) async fn transfer_owner_in(
        &self,
        tx: &mut SqlTx<'_>,
        owner: &VerifiedAccount,
        recipient: UserId,
    ) -> Result<()> {
        self.verify_owner_in(tx, owner).await?;
        let updated = SqlRuntime::execute(SqlExec::Tx(tx), "
            UPDATE server_ownership SET user_id = {} WHERE singleton = 1 AND user_id = {}
              AND EXISTS (SELECT 1 FROM users u JOIN password_credentials p ON p.user_id=u.user_id WHERE u.user_id = {} AND u.role = 'admin' AND u.disabled = {} AND p.must_change=0 AND p.has_password=1)
        ", &[SqlArg::Text(recipient.to_string()), SqlArg::Text(owner.user_id.to_string()),
             SqlArg::Text(recipient.to_string()), SqlArg::Bool(false)]).await?;
        if updated != 1 {
            bail!("Choose an enabled administrator who has a VOLT password.");
        }
        Ok(())
    }

    pub(crate) async fn revoke_all_sessions_in(&self, tx: &mut SqlTx<'_>) -> Result<u64> {
        let now = TimestampMs::now();
        let count = SqlRuntime::execute(
            SqlExec::Tx(tx),
            "UPDATE sessions SET revoked_at_ms = {} WHERE revoked_at_ms IS NULL",
            &[timestamp_arg(now)?],
        )
        .await?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "UPDATE refresh_tokens SET revoked_at_ms = {} WHERE revoked_at_ms IS NULL",
            &[timestamp_arg(now)?],
        )
        .await?;
        Ok(count)
    }

    pub(crate) fn signing_key_status(&self) -> Result<(String, i64)> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT secret_value, updated_at_ms FROM server_secrets WHERE secret_name = {}",
                &[SqlArg::Text(JWT_ACCESS_SIGNING_SEED_NAME.to_owned())],
            )
            .await?
            .context("server signing key unavailable")?;
            let seed = row.text("secret_value")?;
            let fingerprint = blake3::hash(seed.as_bytes()).to_hex()[..12].to_owned();
            Ok((fingerprint, row.i64("updated_at_ms")?))
        })
    }

    pub fn count_enabled_admin_users(&self) -> Result<u32> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            count_query(
                datastore.read_exec(),
                "
                SELECT count(*) AS total_count
                  FROM users
                 WHERE role = 'admin' AND disabled = {}
                ",
                &[SqlArg::Bool(false)],
            )
            .await
        })
    }

    pub fn create_user(
        &self,
        user: UserProfile,
        password_hash: &str,
        policy: &UserPolicy,
    ) -> Result<()> {
        let password_hash = password_hash.to_string();
        let policy = policy.clone();
        self.with_transaction(move |tx| {
            let user = user.clone();
            let password_hash = password_hash.clone();
            let policy = policy.clone();
            Box::pin(async move { create_user_tx(tx, &user, &password_hash, &policy).await })
        })
    }

    pub fn update_password(&self, user_id: UserId, password_hash: &str) -> Result<()> {
        let password_hash = password_hash.to_string();
        self.with_transaction(move |tx| {
            let password_hash = password_hash.clone();
            Box::pin(async move { update_password_tx(tx, user_id, &password_hash).await })
        })
    }

    pub fn update_user_display_name(&self, user_id: UserId, display_name: &str) -> Result<()> {
        let display_name = display_name.to_string();
        self.with_transaction(move |tx| {
            let display_name = display_name.clone();
            Box::pin(async move { update_user_display_name_tx(tx, user_id, &display_name).await })
        })
    }

    pub fn update_user_name(&self, user_id: UserId, username: &str) -> Result<()> {
        let username = username.to_string();
        self.with_transaction(move |tx| {
            let username = username.clone();
            Box::pin(async move { update_user_name_tx(tx, user_id, &username).await })
        })
    }

    pub fn update_user_role(&self, user_id: UserId, role: Role) -> Result<()> {
        self.with_transaction(move |tx| {
            Box::pin(async move { update_user_role_tx(tx, user_id, role).await })
        })
    }

    pub fn update_user_disabled(&self, user_id: UserId, disabled: bool) -> Result<()> {
        self.with_transaction(move |tx| {
            Box::pin(async move { update_user_disabled_tx(tx, user_id, disabled).await })
        })
    }

    pub fn update_user_policy(&self, user_id: UserId, policy: &UserPolicy) -> Result<()> {
        let policy = policy.clone();
        self.with_transaction(move |tx| {
            let policy = policy.clone();
            Box::pin(async move { update_user_policy_tx(tx, user_id, &policy).await })
        })
    }

    pub fn delete_user(&self, user_id: UserId) -> Result<bool> {
        self.with_transaction(move |tx| Box::pin(async move { delete_user_tx(tx, user_id).await }))
    }

    pub fn grant_global_entitlement(
        &self,
        user_id: UserId,
        entitlement: GlobalEntitlement,
    ) -> Result<()> {
        self.with_transaction(move |tx| {
            Box::pin(async move { grant_global_entitlement_tx(tx, user_id, entitlement).await })
        })
    }

    pub fn grant_scoped_entitlement(&self, command: &GrantScopedEntitlementCommand) -> Result<()> {
        if command.resource_kind != command.entitlement.resource_kind() {
            bail!("scoped entitlement does not match resource kind");
        }

        let command = command.clone();
        self.with_transaction(move |tx| {
            let command = command.clone();
            Box::pin(async move { grant_scoped_entitlement_tx(tx, &command).await })
        })
    }

    pub fn list_global_entitlements(&self, user_id: UserId) -> Result<Vec<GlobalEntitlement>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT entitlement
                  FROM global_entitlements
                 WHERE user_id = {}
                 ORDER BY entitlement ASC
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await?
            .iter()
            .map(|row| parse_global_entitlement(row.text("entitlement")?))
            .collect()
        })
    }

    pub fn list_scoped_entitlements(&self, user_id: UserId) -> Result<ScopedGrants> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT resource_kind, resource_id, entitlement
                  FROM scoped_entitlements
                 WHERE user_id = {}
                 ORDER BY resource_kind ASC, resource_id ASC, entitlement ASC
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await?;

            let mut libraries = std::collections::HashMap::new();
            let mut devices = std::collections::HashMap::new();
            let mut sessions = std::collections::HashMap::new();

            for row in &rows {
                let resource_kind = row.text("resource_kind")?;
                let resource_id = row.text("resource_id")?;
                let entitlement = row.text("entitlement")?;
                match resource_kind.as_str() {
                    "library" => libraries
                        .entry(parse_library_id(resource_id)?)
                        .or_insert_with(Vec::new)
                        .push(parse_library_action(entitlement)?),
                    "device" => devices
                        .entry(parse_device_id(resource_id)?)
                        .or_insert_with(Vec::new)
                        .push(parse_device_action(entitlement)?),
                    "session" => sessions
                        .entry(parse_session_id(resource_id)?)
                        .or_insert_with(Vec::new)
                        .push(parse_session_action(entitlement)?),
                    other => bail!("unknown scoped resource kind {other}"),
                }
            }

            Ok((libraries, devices, sessions))
        })
    }

    pub fn upsert_device(&self, registration: &DeviceRegistration) -> Result<DeviceId> {
        let registration = registration.clone();
        self.with_transaction(move |tx| {
            let registration = registration.clone();
            Box::pin(async move { upsert_device_tx(tx, &registration).await })
        })
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceProfile>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT device_id, name, custom_name, platform, client_capabilities_json
                  FROM devices
                 ORDER BY name ASC, device_id ASC
                ",
                &[],
            )
            .await?
            .iter()
            .map(row_to_device_profile)
            .collect()
        })
    }

    pub fn rename_device(&self, device_id: DeviceId, name: &str) -> Result<()> {
        let name = name.to_string();
        self.with_transaction(move |tx| {
            let name = name.clone();
            Box::pin(async move { rename_device_tx(tx, device_id, &name).await })
        })
    }

    pub fn set_device_custom_name(
        &self,
        device_id: DeviceId,
        custom_name: Option<&str>,
    ) -> Result<()> {
        let custom_name = custom_name.map(str::to_string);
        self.with_transaction(move |tx| {
            let custom_name = custom_name.clone();
            Box::pin(async move {
                set_device_custom_name_tx(tx, device_id, custom_name.as_deref()).await
            })
        })
    }

    pub fn update_device_capabilities(
        &self,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<bool> {
        let capabilities = capabilities.clone();
        self.with_transaction(move |tx| {
            let capabilities = capabilities.clone();
            Box::pin(
                async move { update_device_capabilities_tx(tx, device_id, &capabilities).await },
            )
        })
    }

    pub fn delete_device(&self, device_id: DeviceId) -> Result<bool> {
        self.with_transaction(move |tx| {
            Box::pin(async move { delete_device_tx(tx, device_id).await })
        })
    }

    pub(crate) async fn rename_device_in(
        &self,
        tx: &mut SqlTx<'_>,
        device_id: DeviceId,
        name: &str,
    ) -> Result<()> {
        rename_device_tx(tx, device_id, name).await
    }

    pub(crate) async fn set_device_custom_name_in(
        &self,
        tx: &mut SqlTx<'_>,
        device_id: DeviceId,
        custom_name: Option<&str>,
    ) -> Result<()> {
        set_device_custom_name_tx(tx, device_id, custom_name).await
    }

    pub(crate) async fn update_device_capabilities_in(
        &self,
        tx: &mut SqlTx<'_>,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<bool> {
        update_device_capabilities_tx(tx, device_id, capabilities).await
    }

    pub(crate) async fn delete_device_in(
        &self,
        tx: &mut SqlTx<'_>,
        device_id: DeviceId,
    ) -> Result<bool> {
        delete_device_tx(tx, device_id).await
    }

    pub fn create_session(
        &self,
        user_id: UserId,
        device_id: DeviceId,
        authentication_method: AuthenticationMethod,
    ) -> Result<SessionSummary> {
        self.with_transaction(move |tx| {
            Box::pin(async move {
                create_session_tx(tx, user_id, device_id, authentication_method).await
            })
        })
    }

    pub fn load_session(&self, session_id: SessionId) -> Result<Option<StoredSession>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            fetch_optional_session(
                datastore.read_exec(),
                "
                SELECT session_id, user_id, device_id, authentication_method,
                       created_at_ms, last_seen_at_ms, revoked_at_ms
                  FROM sessions
                 WHERE session_id = {}
                ",
                &[SqlArg::Text(session_id.to_string())],
            )
            .await
        })
    }

    pub fn list_sessions(&self) -> Result<Vec<StoredSession>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            fetch_sessions(
                datastore.read_exec(),
                "
                SELECT session_id, user_id, device_id, authentication_method,
                       created_at_ms, last_seen_at_ms, revoked_at_ms
                  FROM sessions
                 ORDER BY last_seen_at_ms DESC, session_id ASC
                ",
                &[],
            )
            .await
        })
    }

    pub fn list_sessions_for_user(&self, user_id: UserId) -> Result<Vec<StoredSession>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            fetch_sessions(
                datastore.read_exec(),
                "
                SELECT session_id, user_id, device_id, authentication_method,
                       created_at_ms, last_seen_at_ms, revoked_at_ms
                  FROM sessions
                 WHERE user_id = {}
                 ORDER BY last_seen_at_ms DESC, session_id ASC
                ",
                &[SqlArg::Text(user_id.to_string())],
            )
            .await
        })
    }

    pub fn store_refresh_token(
        &self,
        token_id: &str,
        session_id: SessionId,
        token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        let token_id = token_id.to_string();
        let token_hash = token_hash.to_string();
        self.with_transaction(move |tx| {
            let token_id = token_id.clone();
            let token_hash = token_hash.clone();
            Box::pin(async move {
                store_refresh_token_tx(tx, &token_id, session_id, &token_hash, expires_at).await
            })
        })
    }

    pub fn replace_refresh_tokens_for_session(
        &self,
        session_id: SessionId,
        token_id: &str,
        token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        let token_id = token_id.to_string();
        let token_hash = token_hash.to_string();
        self.with_transaction(move |tx| {
            let token_id = token_id.clone();
            let token_hash = token_hash.clone();
            Box::pin(async move {
                replace_refresh_tokens_for_session_tx(
                    tx,
                    session_id,
                    &token_id,
                    &token_hash,
                    expires_at,
                )
                .await
            })
        })
    }

    pub fn load_refresh_token(&self, token_id: &str) -> Result<Option<RefreshTokenRecord>> {
        let token_id = token_id.to_string();
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT token_id, session_id, token_hash, expires_at_ms, revoked_at_ms
                  FROM refresh_tokens
                 WHERE token_id = {}
                ",
                &[SqlArg::Text(token_id)],
            )
            .await?
            .as_ref()
            .map(row_to_refresh_token)
            .transpose()
        })
    }

    pub fn rotate_refresh_token(
        &self,
        old_token_id: &str,
        new_token_id: &str,
        session_id: SessionId,
        new_token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        let old_token_id = old_token_id.to_string();
        let new_token_id = new_token_id.to_string();
        let new_token_hash = new_token_hash.to_string();
        self.with_transaction(move |tx| {
            let old_token_id = old_token_id.clone();
            let new_token_id = new_token_id.clone();
            let new_token_hash = new_token_hash.clone();
            Box::pin(async move {
                rotate_refresh_token_tx(
                    tx,
                    &old_token_id,
                    &new_token_id,
                    session_id,
                    &new_token_hash,
                    expires_at,
                )
                .await
            })
        })
    }

    pub fn revoke_session(&self, session_id: SessionId) -> Result<()> {
        self.with_transaction(move |tx| {
            Box::pin(async move { revoke_session_tx(tx, session_id).await })
        })
    }

    pub fn revoke_sessions_for_user(
        &self,
        user_id: UserId,
        except_session_id: Option<SessionId>,
    ) -> Result<u32> {
        self.with_transaction(move |tx| {
            Box::pin(
                async move { revoke_sessions_for_user_tx(tx, user_id, except_session_id).await },
            )
        })
    }

    pub(crate) async fn create_user_in(
        &self,
        tx: &mut SqlTx<'_>,
        user: &UserProfile,
        password_hash: &str,
        policy: &UserPolicy,
    ) -> Result<()> {
        create_user_tx(tx, user, password_hash, policy).await
    }

    pub(crate) async fn update_password_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        password_hash: &str,
    ) -> Result<()> {
        update_password_tx(tx, user_id, password_hash).await
    }

    pub(crate) async fn update_user_display_name_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        display_name: &str,
    ) -> Result<()> {
        update_user_display_name_tx(tx, user_id, display_name).await
    }

    pub(crate) async fn update_user_name_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        username: &str,
    ) -> Result<()> {
        update_user_name_tx(tx, user_id, username).await
    }

    pub(crate) async fn update_user_role_guarding_last_admin_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        role: Role,
    ) -> Result<bool> {
        update_user_role_guarding_last_admin_tx(tx, user_id, role).await
    }

    pub(crate) async fn update_user_disabled_guarding_last_admin_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        disabled: bool,
    ) -> Result<bool> {
        update_user_disabled_guarding_last_admin_tx(tx, user_id, disabled).await
    }

    pub(crate) async fn update_user_policy_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        policy: &UserPolicy,
    ) -> Result<()> {
        update_user_policy_tx(tx, user_id, policy).await
    }

    pub(crate) async fn delete_user_in(&self, tx: &mut SqlTx<'_>, user_id: UserId) -> Result<bool> {
        delete_user_tx(tx, user_id).await
    }

    pub(crate) async fn grant_global_entitlement_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        entitlement: GlobalEntitlement,
    ) -> Result<()> {
        grant_global_entitlement_tx(tx, user_id, entitlement).await
    }

    pub(crate) async fn grant_scoped_entitlement_in(
        &self,
        tx: &mut SqlTx<'_>,
        command: &GrantScopedEntitlementCommand,
    ) -> Result<()> {
        grant_scoped_entitlement_tx(tx, command).await
    }

    pub(crate) async fn upsert_device_in(
        &self,
        tx: &mut SqlTx<'_>,
        registration: &DeviceRegistration,
    ) -> Result<DeviceId> {
        upsert_device_tx(tx, registration).await
    }

    pub(crate) async fn create_session_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        device_id: DeviceId,
        authentication_method: AuthenticationMethod,
    ) -> Result<SessionSummary> {
        create_session_tx(tx, user_id, device_id, authentication_method).await
    }

    pub(crate) async fn store_refresh_token_in(
        &self,
        tx: &mut SqlTx<'_>,
        token_id: &str,
        session_id: SessionId,
        token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        store_refresh_token_tx(tx, token_id, session_id, token_hash, expires_at).await
    }

    pub(crate) async fn replace_refresh_tokens_for_session_in(
        &self,
        tx: &mut SqlTx<'_>,
        session_id: SessionId,
        token_id: &str,
        token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        replace_refresh_tokens_for_session_tx(tx, session_id, token_id, token_hash, expires_at)
            .await
    }

    pub(crate) async fn rotate_refresh_token_in(
        &self,
        tx: &mut SqlTx<'_>,
        old_token_id: &str,
        new_token_id: &str,
        session_id: SessionId,
        new_token_hash: &str,
        expires_at: TimestampMs,
    ) -> Result<()> {
        rotate_refresh_token_tx(
            tx,
            old_token_id,
            new_token_id,
            session_id,
            new_token_hash,
            expires_at,
        )
        .await
    }

    pub(crate) async fn revoke_session_in(
        &self,
        tx: &mut SqlTx<'_>,
        session_id: SessionId,
    ) -> Result<()> {
        revoke_session_tx(tx, session_id).await
    }

    pub(crate) async fn revoke_sessions_for_user_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        except_session_id: Option<SessionId>,
    ) -> Result<u32> {
        revoke_sessions_for_user_tx(tx, user_id, except_session_id).await
    }

    pub(crate) async fn rotate_jwt_signing_seed_in(&self, tx: &mut SqlTx<'_>) -> Result<String> {
        rotate_jwt_signing_seed_tx(tx).await
    }
}

async fn fetch_users(exec: SqlExec<'_, '_>, sql: &str, args: &[SqlArg]) -> Result<Vec<StoredUser>> {
    SqlRuntime::fetch_all(exec, sql, args)
        .await?
        .iter()
        .map(row_to_stored_user)
        .collect()
}

async fn fetch_optional_user(
    exec: SqlExec<'_, '_>,
    sql: &str,
    args: &[SqlArg],
) -> Result<Option<StoredUser>> {
    SqlRuntime::fetch_optional(exec, sql, args)
        .await?
        .as_ref()
        .map(row_to_stored_user)
        .transpose()
}

async fn fetch_sessions(
    exec: SqlExec<'_, '_>,
    sql: &str,
    args: &[SqlArg],
) -> Result<Vec<StoredSession>> {
    SqlRuntime::fetch_all(exec, sql, args)
        .await?
        .iter()
        .map(row_to_stored_session)
        .collect()
}

async fn fetch_optional_session(
    exec: SqlExec<'_, '_>,
    sql: &str,
    args: &[SqlArg],
) -> Result<Option<StoredSession>> {
    SqlRuntime::fetch_optional(exec, sql, args)
        .await?
        .as_ref()
        .map(row_to_stored_session)
        .transpose()
}

async fn count_query(exec: SqlExec<'_, '_>, sql: &str, args: &[SqlArg]) -> Result<u32> {
    let count = SqlRuntime::fetch_optional(exec, sql, args)
        .await?
        .map(|row| row.i64("total_count"))
        .transpose()?
        .unwrap_or(0);
    u32_from_i64(count, "total_count")
}

async fn create_user_tx(
    tx: &mut SqlTx<'_>,
    user: &UserProfile,
    password_hash: &str,
    policy: &UserPolicy,
) -> Result<()> {
    let now = TimestampMs::now();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO users (user_id, username, display_name, role, disabled, created_at_ms, updated_at_ms)
        VALUES ({}, {}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(user.id.to_string()),
            SqlArg::Text(user.username.clone()),
            SqlArg::Text(user.display_name.clone()),
            SqlArg::Text(user.role.as_str().to_string()),
            SqlArg::Bool(user.disabled),
            timestamp_arg(now)?,
            timestamp_arg(now)?,
        ],
    )
    .await?;
    // The singleton exists on fresh installs and is backfilled by migration for existing servers.
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "UPDATE server_ownership SET user_id = {} WHERE singleton = 1 AND user_id IS NULL",
        &[SqlArg::Text(user.id.to_string())],
    ).await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO password_credentials (user_id, password_hash, updated_at_ms)
        VALUES ({}, {}, {})
        ",
        &[
            SqlArg::Text(user.id.to_string()),
            SqlArg::Text(password_hash.to_string()),
            timestamp_arg(now)?,
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO user_policies (
            user_id, remote_access_allowed, playback_allowed, download_allowed,
            transcoding_allowed, max_active_sessions
        )
        VALUES ({}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(user.id.to_string()),
            SqlArg::Bool(policy.remote_access_allowed),
            SqlArg::Bool(policy.playback_allowed),
            SqlArg::Bool(policy.download_allowed),
            SqlArg::Bool(policy.transcoding_allowed),
            opt_i64_from_opt_u32(policy.max_active_sessions),
        ],
    )
    .await?;
    Ok(())
}

async fn update_password_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    password_hash: &str,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE password_credentials
           SET password_hash = {}, updated_at_ms = {}, must_change = 0, has_password = 1
         WHERE user_id = {}
        ",
        &[
            SqlArg::Text(password_hash.to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    // A new password, however it was set, retires every outstanding reset link.
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM account_links WHERE user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn update_user_display_name_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    display_name: &str,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET display_name = {}, updated_at_ms = {}
         WHERE user_id = {}
        ",
        &[
            SqlArg::Text(display_name.to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_user_name_tx(tx: &mut SqlTx<'_>, user_id: UserId, username: &str) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET username = {}, updated_at_ms = {}
         WHERE user_id = {}
        ",
        &[
            SqlArg::Text(username.to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

/// Serialize changes affecting admin eligibility and transfers across both database engines.
async fn lock_ownership(tx: &mut SqlTx<'_>) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "UPDATE server_ownership SET singleton = 1 WHERE singleton = 1",
        &[],
    )
    .await?;
    Ok(())
}

pub(crate) async fn protect_owner(tx: &mut SqlTx<'_>, target: UserId) -> Result<()> {
    lock_ownership(tx).await?;
    let owner = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT user_id FROM server_ownership WHERE singleton = 1 AND user_id = {}",
        &[SqlArg::Text(target.to_string())],
    )
    .await?;
    if owner.is_some() {
        return Err(AdminGuardError::OwnerProtected.into());
    }
    Ok(())
}

async fn update_user_role_tx(tx: &mut SqlTx<'_>, user_id: UserId, role: Role) -> Result<()> {
    if role != Role::Admin { protect_owner(tx, user_id).await?; }
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET role = {}, updated_at_ms = {}
         WHERE user_id = {}
        ",
        &[
            SqlArg::Text(role.as_str().to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_user_role_guarding_last_admin_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    role: Role,
) -> Result<bool> {
    if role != Role::Admin { protect_owner(tx, user_id).await?; }
    let updated = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET role = {}, updated_at_ms = {}
         WHERE user_id = {}
           AND (
                 role != 'admin'
              OR {} = 'admin'
              OR disabled != {}
              OR (
                     SELECT count(*)
                       FROM users
                      WHERE role = 'admin' AND disabled = {}
                 ) > 1
           )
        ",
        &[
            SqlArg::Text(role.as_str().to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(role.as_str().to_string()),
            SqlArg::Bool(false),
            SqlArg::Bool(false),
        ],
    )
    .await?;
    Ok(updated > 0)
}

async fn update_user_disabled_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    disabled: bool,
) -> Result<()> {
    if disabled { protect_owner(tx, user_id).await?; }
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET disabled = {}, updated_at_ms = {}
         WHERE user_id = {}
        ",
        &[
            SqlArg::Bool(disabled),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_user_disabled_guarding_last_admin_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    disabled: bool,
) -> Result<bool> {
    if disabled { protect_owner(tx, user_id).await?; }
    if !disabled {
        update_user_disabled_tx(tx, user_id, disabled).await?;
        return Ok(true);
    }

    let updated = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE users
           SET disabled = {}, updated_at_ms = {}
         WHERE user_id = {}
           AND (
                 role != 'admin'
              OR disabled != {}
              OR (
                     SELECT count(*)
                       FROM users
                      WHERE role = 'admin' AND disabled = {}
                 ) > 1
           )
        ",
        &[
            SqlArg::Bool(disabled),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(user_id.to_string()),
            SqlArg::Bool(false),
            SqlArg::Bool(false),
        ],
    )
    .await?;
    Ok(updated > 0)
}

async fn update_user_policy_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    policy: &UserPolicy,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE user_policies
           SET remote_access_allowed = {},
               playback_allowed = {},
               download_allowed = {},
               transcoding_allowed = {},
               max_active_sessions = {}
         WHERE user_id = {}
        ",
        &[
            SqlArg::Bool(policy.remote_access_allowed),
            SqlArg::Bool(policy.playback_allowed),
            SqlArg::Bool(policy.download_allowed),
            SqlArg::Bool(policy.transcoding_allowed),
            opt_i64_from_opt_u32(policy.max_active_sessions),
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn delete_user_tx(tx: &mut SqlTx<'_>, user_id: UserId) -> Result<bool> {
    protect_owner(tx, user_id).await?;
    let Some(stored) = fetch_optional_user(
        SqlExec::Tx(tx),
        "
        SELECT u.user_id, u.username, u.display_name, u.role, u.disabled, u.created_at_ms,
               pc.password_hash,
               up.remote_access_allowed, up.playback_allowed, up.download_allowed,
               up.transcoding_allowed, up.max_active_sessions
          FROM users u
          LEFT JOIN password_credentials pc ON pc.user_id = u.user_id
          LEFT JOIN user_policies up ON up.user_id = u.user_id
         WHERE u.user_id = {}
        ",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?
    else {
        return Ok(false);
    };

    if stored.user.role == Role::Admin && !stored.user.disabled {
        let enabled_admin_count = count_enabled_admin_users_for_delete_tx(tx).await?;
        if enabled_admin_count <= 1 {
            return Err(AdminGuardError::LastAdmin.into());
        }
    }

    delete_user_owned_collection_rows(tx, user_id).await?;
    delete_user_owned_playlist_rows(tx, user_id).await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM user_item_data WHERE user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM users WHERE user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?;

    Ok(true)
}

async fn count_enabled_admin_users_for_delete_tx(tx: &mut SqlTx<'_>) -> Result<u32> {
    count_query(
        SqlExec::Tx(tx),
        "
        SELECT COUNT(*) AS total_count
          FROM users
         WHERE role = 'admin'
           AND disabled = {}
        ",
        &[SqlArg::Bool(false)],
    )
    .await
}

async fn delete_user_owned_playlist_rows(tx: &mut SqlTx<'_>, user_id: UserId) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        DELETE FROM playlist_items
         WHERE playlist_id IN (
             SELECT playlist_id FROM playlists WHERE owner_user_id = {}
         )
            OR added_by_user_id = {}
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        DELETE FROM playlist_shares
         WHERE playlist_id IN (
             SELECT playlist_id FROM playlists WHERE owner_user_id = {}
         )
            OR user_id = {}
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM playlists WHERE owner_user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn delete_user_owned_collection_rows(tx: &mut SqlTx<'_>, user_id: UserId) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        DELETE FROM collection_items
         WHERE collection_id IN (
             SELECT collection_id FROM collections WHERE owner_user_id = {}
         )
            OR added_by_user_id = {}
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(user_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM collections WHERE owner_user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn grant_global_entitlement_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    entitlement: GlobalEntitlement,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO global_entitlements (user_id, entitlement)
        VALUES ({}, {})
        ON CONFLICT (user_id, entitlement) DO NOTHING
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(entitlement.as_str().to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn grant_scoped_entitlement_tx(
    tx: &mut SqlTx<'_>,
    command: &GrantScopedEntitlementCommand,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO scoped_entitlements (user_id, resource_kind, resource_id, entitlement)
        VALUES ({}, {}, {}, {})
        ON CONFLICT (user_id, resource_kind, resource_id, entitlement) DO NOTHING
        ",
        &[
            SqlArg::Text(command.user_id.to_string()),
            SqlArg::Text(resource_kind_to_str(command.resource_kind).to_string()),
            SqlArg::Text(command.resource_id.clone()),
            SqlArg::Text(command.entitlement.as_str().to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn upsert_device_tx(
    tx: &mut SqlTx<'_>,
    registration: &DeviceRegistration,
) -> Result<DeviceId> {
    let now = TimestampMs::now();
    let existing = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT device_id FROM devices WHERE client_device_id = {}",
        &[SqlArg::Text(registration.client_device_id.clone())],
    )
    .await?
    .map(|row| parse_device_id(row.text("device_id")?))
    .transpose()?;

    let device_id = existing.unwrap_or_else(DeviceId::new);
    if existing.is_some() {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            UPDATE devices
               SET name = {}, platform = {}, updated_at_ms = {}, last_seen_at_ms = {}
             WHERE device_id = {}
            ",
            &[
                SqlArg::Text(registration.name.clone()),
                SqlArg::Text(registration.platform.clone()),
                timestamp_arg(now)?,
                timestamp_arg(now)?,
                SqlArg::Text(device_id.to_string()),
            ],
        )
        .await?;
    } else {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO devices (
                device_id, client_device_id, name, platform, created_at_ms, updated_at_ms, last_seen_at_ms
            )
            VALUES ({}, {}, {}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(device_id.to_string()),
                SqlArg::Text(registration.client_device_id.clone()),
                SqlArg::Text(registration.name.clone()),
                SqlArg::Text(registration.platform.clone()),
                timestamp_arg(now)?,
                timestamp_arg(now)?,
                timestamp_arg(now)?,
            ],
        )
        .await?;
    }

    Ok(device_id)
}

async fn rename_device_tx(tx: &mut SqlTx<'_>, device_id: DeviceId, name: &str) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE devices
           SET name = {}, updated_at_ms = {}
         WHERE device_id = {}
        ",
        &[
            SqlArg::Text(name.to_string()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(device_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn set_device_custom_name_tx(
    tx: &mut SqlTx<'_>,
    device_id: DeviceId,
    custom_name: Option<&str>,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE devices
           SET custom_name = {}, updated_at_ms = {}
         WHERE device_id = {}
        ",
        &[
            SqlArg::OptText(custom_name.map(str::to_string)),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(device_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn update_device_capabilities_tx(
    tx: &mut SqlTx<'_>,
    device_id: DeviceId,
    capabilities: &DeviceClientCapabilities,
) -> Result<bool> {
    let affected = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE devices
           SET client_capabilities_json = {}, updated_at_ms = {}
         WHERE device_id = {}
        ",
        &[
            SqlArg::Text(serde_json::to_string(capabilities)?),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(device_id.to_string()),
        ],
    )
    .await?;
    Ok(affected > 0)
}

async fn delete_device_tx(tx: &mut SqlTx<'_>, device_id: DeviceId) -> Result<bool> {
    let deleted = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        DELETE FROM devices
         WHERE device_id = {}
        ",
        &[SqlArg::Text(device_id.to_string())],
    )
    .await?;
    Ok(deleted > 0)
}

/// Applies the account's limit on devices signed in at once. Signing in again on a
/// device that is already signed in never uses up another place.
async fn ensure_device_allowed(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    device_id: DeviceId,
) -> Result<()> {
    let limit = SqlRuntime::fetch_optional(
        SqlExec::Tx(&mut *tx),
        "SELECT max_active_sessions FROM user_policies WHERE user_id = {}",
        &[SqlArg::Text(user_id.to_string())],
    )
    .await?
    .map(|row| row.opt_i64("max_active_sessions"))
    .transpose()?
    .flatten();
    if let Some(limit) = limit
        && i64::from(count_other_devices(SqlExec::Tx(tx), user_id, device_id, None).await?) >= limit
    {
        return Err(IdentityAuthError::MaxActiveSessionsExceeded.into());
    }
    Ok(())
}

/// Counts the account's devices, other than `device_id`, that can still stay signed
/// in: signed out and expired sessions do not count. With `used_since`, only those
/// used after that moment.
async fn count_other_devices(
    exec: SqlExec<'_, '_>,
    user_id: UserId,
    device_id: DeviceId,
    used_since: Option<TimestampMs>,
) -> Result<u32> {
    count_query(
        exec,
        "
        SELECT count(DISTINCT s.device_id) AS total_count
          FROM sessions s
         WHERE s.user_id = {} AND s.device_id <> {} AND s.revoked_at_ms IS NULL
           AND s.last_seen_at_ms > {}
           AND EXISTS (
               SELECT 1 FROM refresh_tokens r
                WHERE r.session_id = s.session_id AND r.revoked_at_ms IS NULL
                  AND r.expires_at_ms > {}
           )
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(device_id.to_string()),
            timestamp_arg(used_since.unwrap_or(TimestampMs(0)))?,
            timestamp_arg(TimestampMs::now())?,
        ],
    )
    .await
}

async fn create_session_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    device_id: DeviceId,
    authentication_method: AuthenticationMethod,
) -> Result<SessionSummary> {
    // Serialize new sessions (including exchange grants) against administrator password resets.
    let valid = tx.execute("UPDATE password_credentials SET must_change=must_change WHERE user_id={} AND must_change=0", &[SqlArg::Text(user_id.to_string())]).await?;
    if valid != 1 { return Err(super::service::PasswordChangeRequired.into()); }
    ensure_device_allowed(tx, user_id, device_id).await?;
    let session_id = SessionId::new();
    let now = TimestampMs::now();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO sessions (
            session_id, user_id, device_id, authentication_method, created_at_ms, last_seen_at_ms, revoked_at_ms
        )
        VALUES ({}, {}, {}, {}, {}, {}, NULL)
        ",
        &[
            SqlArg::Text(session_id.to_string()),
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(device_id.to_string()),
            SqlArg::Text(authentication_method_to_str(authentication_method).to_string()),
            timestamp_arg(now)?,
            timestamp_arg(now)?,
        ],
    )
    .await?;
    Ok(session_summary(
        session_id,
        user_id,
        device_id,
        authentication_method,
        now,
        false,
    ))
}

async fn store_refresh_token_tx(
    tx: &mut SqlTx<'_>,
    token_id: &str,
    session_id: SessionId,
    token_hash: &str,
    expires_at: TimestampMs,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO refresh_tokens (token_id, session_id, token_hash, expires_at_ms, rotated_at_ms, revoked_at_ms)
        VALUES ({}, {}, {}, {}, NULL, NULL)
        ",
        &[
            SqlArg::Text(token_id.to_string()),
            SqlArg::Text(session_id.to_string()),
            SqlArg::Text(token_hash.to_string()),
            timestamp_arg(expires_at)?,
        ],
    )
    .await?;
    Ok(())
}

async fn replace_refresh_tokens_for_session_tx(
    tx: &mut SqlTx<'_>,
    session_id: SessionId,
    token_id: &str,
    token_hash: &str,
    expires_at: TimestampMs,
) -> Result<()> {
    let now = TimestampMs::now();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE refresh_tokens
           SET revoked_at_ms = {}
         WHERE session_id = {} AND revoked_at_ms IS NULL
        ",
        &[timestamp_arg(now)?, SqlArg::Text(session_id.to_string())],
    )
    .await?;
    store_refresh_token_tx(tx, token_id, session_id, token_hash, expires_at).await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE sessions
           SET last_seen_at_ms = {}
         WHERE session_id = {}
        ",
        &[timestamp_arg(now)?, SqlArg::Text(session_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn rotate_refresh_token_tx(
    tx: &mut SqlTx<'_>,
    old_token_id: &str,
    new_token_id: &str,
    session_id: SessionId,
    new_token_hash: &str,
    expires_at: TimestampMs,
) -> Result<()> {
    let now = TimestampMs::now();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE refresh_tokens
           SET rotated_at_ms = {}, revoked_at_ms = {}
         WHERE token_id = {}
        ",
        &[
            timestamp_arg(now)?,
            timestamp_arg(now)?,
            SqlArg::Text(old_token_id.to_string()),
        ],
    )
    .await?;
    store_refresh_token_tx(tx, new_token_id, session_id, new_token_hash, expires_at).await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE sessions
           SET last_seen_at_ms = {}
         WHERE session_id = {}
        ",
        &[timestamp_arg(now)?, SqlArg::Text(session_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn revoke_session_tx(tx: &mut SqlTx<'_>, session_id: SessionId) -> Result<()> {
    let now = TimestampMs::now();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE sessions
           SET revoked_at_ms = {}
         WHERE session_id = {} AND revoked_at_ms IS NULL
        ",
        &[timestamp_arg(now)?, SqlArg::Text(session_id.to_string())],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE refresh_tokens
           SET revoked_at_ms = {}
         WHERE session_id = {} AND revoked_at_ms IS NULL
        ",
        &[timestamp_arg(now)?, SqlArg::Text(session_id.to_string())],
    )
    .await?;
    Ok(())
}

async fn revoke_sessions_for_user_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    except_session_id: Option<SessionId>,
) -> Result<u32> {
    let now = TimestampMs::now();
    let revoked_session_count = match except_session_id {
        Some(except_session_id) => {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                "
            UPDATE sessions
               SET revoked_at_ms = {}
             WHERE user_id = {} AND revoked_at_ms IS NULL AND session_id <> {}
            ",
                &[
                    timestamp_arg(now)?,
                    SqlArg::Text(user_id.to_string()),
                    SqlArg::Text(except_session_id.to_string()),
                ],
            )
            .await?
        }
        None => {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                "
            UPDATE sessions
               SET revoked_at_ms = {}
             WHERE user_id = {} AND revoked_at_ms IS NULL
            ",
                &[timestamp_arg(now)?, SqlArg::Text(user_id.to_string())],
            )
            .await?
        }
    };

    match except_session_id {
        Some(except_session_id) => {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                "
                UPDATE refresh_tokens
                   SET revoked_at_ms = {}
                 WHERE session_id IN (
                    SELECT session_id FROM sessions
                     WHERE user_id = {} AND session_id <> {}
                 ) AND revoked_at_ms IS NULL
                ",
                &[
                    timestamp_arg(now)?,
                    SqlArg::Text(user_id.to_string()),
                    SqlArg::Text(except_session_id.to_string()),
                ],
            )
            .await?;
        }
        None => {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                "
                UPDATE refresh_tokens
                   SET revoked_at_ms = {}
                 WHERE session_id IN (
                    SELECT session_id FROM sessions WHERE user_id = {}
                 ) AND revoked_at_ms IS NULL
                ",
                &[timestamp_arg(now)?, SqlArg::Text(user_id.to_string())],
            )
            .await?;
        }
    }

    u32::try_from(revoked_session_count).context("revoked session count does not fit in u32")
}

async fn rotate_jwt_signing_seed_tx(tx: &mut SqlTx<'_>) -> Result<String> {
    let next_seed = generate_server_secret();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE server_secrets
           SET secret_value = {}, updated_at_ms = {}
         WHERE secret_name = {}
        ",
        &[
            SqlArg::Text(next_seed.clone()),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Text(JWT_ACCESS_SIGNING_SEED_NAME.to_string()),
        ],
    )
    .await?;
    Ok(next_seed)
}

fn row_to_stored_user(row: &SqlRow) -> Result<StoredUser> {
    Ok(StoredUser {
        user: UserProfile {
            id: parse_user_id(row.text("user_id")?)?,
            username: row.text("username")?,
            display_name: row.text("display_name")?,
            role: parse_role(row.text("role")?)?,
            disabled: row.bool("disabled")?,
        },
        policy: UserPolicy {
            remote_access_allowed: row.bool("remote_access_allowed")?,
            playback_allowed: row.bool("playback_allowed")?,
            download_allowed: row.bool("download_allowed")?,
            transcoding_allowed: row.bool("transcoding_allowed")?,
            max_active_sessions: row
                .opt_i64("max_active_sessions")?
                .map(|value| u32_from_i64(value, "max_active_sessions"))
                .transpose()?,
        },
    })
}

fn row_to_user_with_password(row: &SqlRow) -> Result<(StoredUser, PasswordCredentialRecord)> {
    Ok((row_to_stored_user(row)?, row_to_password_credential(row)?))
}

fn row_to_password_credential(row: &SqlRow) -> Result<PasswordCredentialRecord> {
    Ok(PasswordCredentialRecord {
        password_hash: row.text("password_hash")?,
        updated_at: TimestampMs(u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?),
    })
}

fn row_to_device_profile(row: &SqlRow) -> Result<DeviceProfile> {
    let raw_device_id = row.text("device_id")?;
    let platform = row.text("platform")?;
    let client_capabilities = parse_device_client_capabilities(
        row.opt_text("client_capabilities_json")?,
        &raw_device_id,
    )?;
    let capabilities = client_capabilities
        .as_ref()
        .map(|client_capabilities| {
            device_capabilities_from_client_capabilities(client_capabilities, &platform)
        })
        .unwrap_or_else(|| platform_capabilities(&platform));
    Ok(DeviceProfile {
        id: parse_device_id(raw_device_id)?,
        name: row.text("name")?,
        custom_name: row.opt_text("custom_name")?,
        platform,
        capabilities,
        client_capabilities,
    })
}

fn row_to_stored_session(row: &SqlRow) -> Result<StoredSession> {
    let user_id = parse_user_id(row.text("user_id")?)?;
    Ok(StoredSession {
        summary: session_summary(
            parse_session_id(row.text("session_id")?)?,
            user_id,
            parse_device_id(row.text("device_id")?)?,
            parse_authentication_method(row.text("authentication_method")?)?,
            TimestampMs(u64_from_i64(
                row.i64("last_seen_at_ms")?,
                "last_seen_at_ms",
            )?),
            row.opt_i64("revoked_at_ms")?.is_some(),
        ),
        user_id,
        created_at: TimestampMs(u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?),
    })
}

fn row_to_refresh_token(row: &SqlRow) -> Result<RefreshTokenRecord> {
    Ok(RefreshTokenRecord {
        token_id: row.text("token_id")?,
        session_id: parse_session_id(row.text("session_id")?)?,
        token_hash: row.text("token_hash")?,
        expires_at: TimestampMs(u64_from_i64(row.i64("expires_at_ms")?, "expires_at_ms")?),
        revoked: row.opt_i64("revoked_at_ms")?.is_some(),
    })
}

fn parse_user_id(value: String) -> Result<UserId> {
    UserId::from_str(&value).with_context(|| format!("invalid user_id {value}"))
}

fn parse_device_id(value: String) -> Result<DeviceId> {
    DeviceId::from_str(&value).with_context(|| format!("invalid device_id {value}"))
}

fn parse_session_id(value: String) -> Result<SessionId> {
    SessionId::from_str(&value).with_context(|| format!("invalid session_id {value}"))
}

fn parse_library_id(value: String) -> Result<LibraryId> {
    LibraryId::from_str(&value).with_context(|| format!("invalid library_id {value}"))
}

fn parse_role(value: String) -> Result<Role> {
    match value.as_str() {
        "anonymous" => Ok(Role::Anonymous),
        "user" => Ok(Role::User),
        "operator" => Ok(Role::Operator),
        "admin" => Ok(Role::Admin),
        other => bail!("unknown role {other}"),
    }
}

fn parse_global_entitlement(value: String) -> Result<GlobalEntitlement> {
    match value.as_str() {
        "users_read" => Ok(GlobalEntitlement::UsersRead),
        "users_manage" => Ok(GlobalEntitlement::UsersManage),
        "api_keys_manage" => Ok(GlobalEntitlement::ApiKeysManage),
        "library_admin" => Ok(GlobalEntitlement::LibraryAdmin),
        "collections_manage_any" => Ok(GlobalEntitlement::CollectionsManageAny),
        "sessions_view_any" => Ok(GlobalEntitlement::SessionsViewAny),
        "sessions_control_any" => Ok(GlobalEntitlement::SessionsControlAny),
        "playback_control_any" => Ok(GlobalEntitlement::PlaybackControlAny),
        "devices_view_any" => Ok(GlobalEntitlement::DevicesViewAny),
        "devices_manage_any" => Ok(GlobalEntitlement::DevicesManageAny),
        "notifications_manage_any" => Ok(GlobalEntitlement::NotificationsManageAny),
        "metadata_manage_any" => Ok(GlobalEntitlement::MetadataManageAny),
        "artwork_manage_any" => Ok(GlobalEntitlement::ArtworkManageAny),
        "subtitles_manage_any" => Ok(GlobalEntitlement::SubtitlesManageAny),
        "lyrics_manage_any" => Ok(GlobalEntitlement::LyricsManageAny),
        "trickplay_manage_any" => Ok(GlobalEntitlement::TrickplayManageAny),
        "plugins_manage" => Ok(GlobalEntitlement::PluginsManage),
        "operations_read" => Ok(GlobalEntitlement::OperationsRead),
        "operations_manage" => Ok(GlobalEntitlement::OperationsManage),
        "backups_manage" => Ok(GlobalEntitlement::BackupsManage),
        "server_lifecycle_manage" => Ok(GlobalEntitlement::ServerLifecycleManage),
        "library_watch_all" => Ok(GlobalEntitlement::LibraryWatchAll),
        other => bail!("unknown global entitlement {other}"),
    }
}

fn parse_library_action(value: String) -> Result<LibraryAction> {
    Ok(match value.as_str() {
        "browse" => LibraryAction::Browse,
        "play" => LibraryAction::Play,
        "download" => LibraryAction::Download,
        "metadata_manage" => LibraryAction::MetadataManage,
        "delete_content" => LibraryAction::DeleteContent,
        "manage" => LibraryAction::Manage,
        other => bail!("unknown library action {other}"),
    })
}

fn parse_device_action(value: String) -> Result<DeviceAction> {
    Ok(match value.as_str() {
        "use" => DeviceAction::Use,
        "manage" => DeviceAction::Manage,
        other => bail!("unknown device action {other}"),
    })
}

fn parse_session_action(value: String) -> Result<SessionAction> {
    Ok(match value.as_str() {
        "view" => SessionAction::View,
        "control" => SessionAction::Control,
        other => bail!("unknown session action {other}"),
    })
}

fn parse_authentication_method(value: String) -> Result<AuthenticationMethod> {
    match value.as_str() {
        "local_password" => Ok(AuthenticationMethod::LocalPassword),
        "refresh_token" => Ok(AuthenticationMethod::RefreshToken),
        "session_token" => Ok(AuthenticationMethod::SessionToken),
        "system" => Ok(AuthenticationMethod::System),
        other => bail!("unknown authentication method {other}"),
    }
}

fn authentication_method_to_str(value: AuthenticationMethod) -> &'static str {
    match value {
        AuthenticationMethod::LocalPassword => "local_password",
        AuthenticationMethod::RefreshToken => "refresh_token",
        AuthenticationMethod::SessionToken => "session_token",
        AuthenticationMethod::System => "system",
    }
}

fn resource_kind_to_str(kind: ScopedResourceKind) -> &'static str {
    match kind {
        ScopedResourceKind::Library => "library",
        ScopedResourceKind::Device => "device",
        ScopedResourceKind::Session => "session",
    }
}

fn timestamp_arg(timestamp: TimestampMs) -> Result<SqlArg> {
    Ok(SqlArg::I64(i64_from_u64(timestamp.0, "timestamp_ms")?))
}

fn opt_i64_from_opt_u32(value: Option<u32>) -> SqlArg {
    SqlArg::OptI64(value.map(i64::from))
}

fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

fn u32_from_i64(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{field} is negative or too large"))
}

fn parse_device_client_capabilities(
    raw: Option<String>,
    device_id: &str,
) -> Result<Option<DeviceClientCapabilities>> {
    raw.as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .map(|raw| {
            serde_json::from_str(raw)
                .with_context(|| format!("invalid client capabilities for device {device_id}"))
        })
        .transpose()
}

fn device_capabilities_from_client_capabilities(
    capabilities: &DeviceClientCapabilities,
    platform: &str,
) -> Vec<DeviceCapability> {
    if capabilities.supports_media_control
        || capabilities.playable_media_types.iter().any(|media_type| {
            media_type.eq_ignore_ascii_case("Audio") || media_type.eq_ignore_ascii_case("Video")
        })
    {
        vec![playback_capability_for_platform(platform)]
    } else {
        Vec::new()
    }
}

fn platform_capabilities(platform: &str) -> Vec<DeviceCapability> {
    let playback = playback_capability_for_platform(platform);

    match platform {
        "web" => vec![playback, DeviceCapability::Trickplay],
        "ios" | "android" | "androidtv" | "appletv" => vec![
            playback,
            DeviceCapability::PushNotifications,
            DeviceCapability::Trickplay,
        ],
        _ => vec![playback],
    }
}

fn playback_capability_for_platform(platform: &str) -> DeviceCapability {
    if platform.eq_ignore_ascii_case("web") {
        DeviceCapability::BrowserPlayback
    } else {
        DeviceCapability::NativePlayback
    }
}

fn generate_server_secret() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}
