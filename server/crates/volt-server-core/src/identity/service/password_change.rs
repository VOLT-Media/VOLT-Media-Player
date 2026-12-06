use super::*;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime};

impl IdentityService {
    pub(crate) fn complete_required_password_change(
        &self,
        username: &str,
        current: &str,
        new: &str,
        factor: Option<String>,
        remote: bool,
    ) -> Result<()> {
        let (stored, credential) = self
            .store
            .find_user_by_username(username.trim())?
            .ok_or(IdentityAuthError::InvalidCredentials)?;
        verify_secret(current, &credential.password_hash)
            .map_err(|_| IdentityAuthError::InvalidCredentials)?;
        if stored.user.disabled || (remote && !stored.policy.remote_access_allowed) {
            return Err(IdentityAuthError::InvalidCredentials.into());
        }
        let user_id = stored.user.id;
        if !self.store.must_change_password(user_id)? {
            bail!("A password change has not been requested.");
        }
        let new = normalize_non_empty(new, "new password")?;
        if new.chars().count() < MIN_SELF_SERVICE_PASSWORD_CHARS {
            return Err(AccountValidationError::PasswordTooShort.into());
        }
        if current == new {
            bail!("Choose a different password.");
        }
        let hash = hash_secret(&new)?;
        let store = self.store.clone();
        self.store.with_transaction(move |tx| {
            let credential = credential.clone();
            let factor = factor.clone();
            let hash = hash.clone();
            let store = store.clone();
            Box::pin(async move {
                // MFA failures must commit their attempt counters. No session is issued here.
                if let Err(error) = authenticator::verify(tx, user_id, factor.as_deref(), authenticator::Purpose::Login).await? {
                    return Ok(Err(error));
                }
                let policy = SqlRuntime::fetch_optional(SqlExec::Tx(tx), "SELECT u.disabled,p.remote_access_allowed FROM users u JOIN user_policies p ON p.user_id=u.user_id WHERE u.user_id={}", &[SqlArg::Text(user_id.to_string())]).await?;
                let policy = policy.ok_or(IdentityAuthError::InvalidCredentials)?;
                if policy.bool("disabled")? || (remote && !policy.bool("remote_access_allowed")?) { return Err(IdentityAuthError::InvalidCredentials.into()); }
                let valid = tx.execute("UPDATE password_credentials SET must_change=must_change WHERE user_id={} AND password_hash={} AND must_change=1", &[SqlArg::Text(user_id.to_string()), SqlArg::Text(credential.password_hash)]).await?;
                anyhow::ensure!(valid == 1, "Credentials changed. Sign in again.");
                store.update_password_in(tx, user_id, &hash).await?;
                store.revoke_sessions_for_user_in(tx, user_id, None).await?;
                insert_event_log_row_tx(tx, PASSWORD_CHANGED_TOPIC.into(), None, serde_json::to_value(PasswordChanged { user_id })?).await?;
                Ok(Ok(()))
            })
        })??;
        self.invalidate_cached_password_credential(user_id)?;
        self.refresh_cached_password_credential(user_id)
    }
}
