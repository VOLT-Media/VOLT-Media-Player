use super::*;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};
use aws_lc_rs::{
    aead, hmac,
    rand::{SecureRandom, SystemRandom},
};
use data_encoding::{BASE32_NOPAD, HEXLOWER};
use serde::Serialize;
use subtle::ConstantTimeEq;

#[derive(Debug, thiserror::Error)]
pub enum FactorError {
    #[error("Enter an authenticator or recovery code.")]
    Required,
    #[error(
        "That code isn't right, or it was already used. Wait for your authenticator app to show a new one, or use a recovery code."
    )]
    Invalid,
    #[error("Too many verification attempts. Try again in five minutes.")]
    RateLimited,
}

impl FactorError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Required => "TWO_FACTOR_REQUIRED",
            Self::Invalid => "TWO_FACTOR_INVALID",
            Self::RateLimited => "TWO_FACTOR_RATE_LIMITED",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Enrollment {
    pub secret: String,
    pub recovery_codes: Vec<String>,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("secure randomness unavailable"))?;
    Ok(bytes)
}

// The wrapping key has the same private storage boundary as the server's session signing key.
// Its independent lifecycle allows signing-key rotation without invalidating authenticators.
async fn wrapping_key(tx: &mut SqlTx<'_>) -> Result<aead::LessSafeKey> {
    let sql =
        "SELECT secret_value FROM server_secrets WHERE secret_name='authenticator_wrapping_key'";
    if SqlRuntime::fetch_optional(SqlExec::Tx(tx), sql, &[])
        .await?
        .is_none()
    {
        tx.execute("INSERT INTO server_secrets(secret_name,secret_value,updated_at_ms) VALUES ('authenticator_wrapping_key',{},{}) ON CONFLICT(secret_name) DO NOTHING",
            &[SqlArg::Text(HEXLOWER.encode(&random::<32>()?)),SqlArg::I64(TimestampMs::now().0 as i64)]).await?;
    }
    let row = SqlRuntime::fetch_optional(SqlExec::Tx(tx), sql, &[])
        .await?
        .ok_or_else(|| anyhow!("authenticator key unavailable"))?;
    let bytes = HEXLOWER.decode(row.text("secret_value")?.as_bytes())?;
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
        .map_err(|_| anyhow!("invalid authenticator wrapping key"))?;
    Ok(aead::LessSafeKey::new(key))
}

async fn seal(tx: &mut SqlTx<'_>, user: UserId, seed: &[u8]) -> Result<String> {
    let nonce = random::<12>()?;
    let mut ciphertext = seed.to_vec();
    wrapping_key(tx)
        .await?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(user.to_string().as_bytes()),
            &mut ciphertext,
        )
        .map_err(|_| anyhow!("authenticator encryption failed"))?;
    Ok(HEXLOWER.encode(&[nonce.as_slice(), &ciphertext].concat()))
}

async fn open(tx: &mut SqlTx<'_>, user: UserId, sealed: &str) -> Result<Vec<u8>> {
    let bytes = HEXLOWER.decode(sealed.as_bytes())?;
    let nonce = bytes
        .get(..12)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| anyhow!("invalid authenticator record"))?;
    let mut ciphertext = bytes[12..].to_vec();
    let seed = wrapping_key(tx)
        .await?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(user.to_string().as_bytes()),
            &mut ciphertext,
        )
        .map_err(|_| anyhow!("authenticator decryption failed"))?;
    Ok(seed.to_vec())
}

fn token(seed: &[u8], step: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, seed);
    let digest = hmac::sign(&key, &step.to_be_bytes());
    let bytes = digest.as_ref();
    let offset = (bytes[bytes.len() - 1] & 15) as usize;
    let value = u32::from_be_bytes([
        bytes[offset] & 127,
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ]);
    format!("{:06}", value % 1_000_000)
}

async fn lock_user(tx: &mut SqlTx<'_>, user: UserId) -> Result<()> {
    tx.execute(
        "UPDATE users SET user_id=user_id WHERE user_id={}",
        &[SqlArg::Text(user.to_string())],
    )
    .await?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    Login,
    Confirm(SessionId),
    Disable,
}

pub(crate) async fn verify(
    tx: &mut SqlTx<'_>,
    user: UserId,
    code: Option<&str>,
    purpose: Purpose,
) -> Result<Result<(), FactorError>> {
    lock_user(tx, user).await?;
    let key = SqlArg::Text(user.to_string());
    let row=SqlRuntime::fetch_optional(SqlExec::Tx(tx),"SELECT sealed_seed,recovery_digests,enrollment_session,enabled,expires_at_ms,last_step,failed_attempts,locked_until_ms FROM account_authenticator WHERE user_id={}",std::slice::from_ref(&key)).await?;
    let Some(row) = row else {
        return Ok(if matches!(purpose, Purpose::Login) {
            Ok(())
        } else {
            Err(FactorError::Invalid)
        });
    };
    let now = TimestampMs::now().0 as i64;
    let enabled = row.i64("enabled")? != 0;
    match purpose {
        Purpose::Login if !enabled => return Ok(Ok(())),
        Purpose::Confirm(session)
            if enabled
                || row.i64("expires_at_ms")? <= now
                || row.text("enrollment_session")? != session.to_string() =>
        {
            return Ok(Err(FactorError::Invalid));
        }
        Purpose::Disable if !enabled => return Ok(Err(FactorError::Invalid)),
        _ => {}
    }
    let locked = row.i64("locked_until_ms")?;
    if locked > now {
        return Ok(Err(FactorError::RateLimited));
    }
    // Authenticator apps show "123 456", and recovery codes are often copied by hand.
    let code: String = code
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if code.is_empty() {
        return Ok(Err(FactorError::Required));
    }
    let last = row.i64("last_step")?;
    let mut digests: Vec<String> = serde_json::from_str(&row.text("recovery_digests")?)?;
    let mut accepted = None;
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        let seed = open(tx, user, &row.text("sealed_seed")?).await?;
        for step in (now / 30_000 - 1)..=(now / 30_000 + 1) {
            if step > last && bool::from(token(&seed, step).as_bytes().ct_eq(code.as_bytes())) {
                accepted = Some(step);
            }
        }
    } else if !matches!(purpose, Purpose::Confirm(_)) && code.len() <= 32 {
        let digest = blake3::hash(code.to_ascii_uppercase().as_bytes())
            .to_hex()
            .to_string();
        if let Some(i) = digests
            .iter()
            .position(|stored| bool::from(stored.as_bytes().ct_eq(digest.as_bytes())))
        {
            digests.remove(i);
            accepted = Some(last);
        }
    }
    if let Some(step) = accepted {
        tx.execute("UPDATE account_authenticator SET last_step={},recovery_digests={},failed_attempts=0,locked_until_ms=0 WHERE user_id={}",&[SqlArg::I64(step),SqlArg::Text(serde_json::to_string(&digests)?),key]).await?;
        return Ok(Ok(()));
    }
    let attempts = if locked > 0 {
        1
    } else {
        row.i64("failed_attempts")? + 1
    };
    let until = if attempts >= 5 { now + 300_000 } else { 0 };
    tx.execute(
        "UPDATE account_authenticator SET failed_attempts={},locked_until_ms={} WHERE user_id={}",
        &[SqlArg::I64(attempts), SqlArg::I64(until), key],
    )
    .await?;
    Ok(Err(if until > 0 {
        FactorError::RateLimited
    } else {
        FactorError::Invalid
    }))
}

impl IdentityService {
    pub fn authenticator_enabled(&self, actor: &ActorContext) -> Result<bool> {
        let user = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to view two-step verification."))?;
        self.store.with_transaction(move |tx| {
            Box::pin(async move {
                let row = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT enabled FROM account_authenticator WHERE user_id={}",
                    &[SqlArg::Text(user.to_string())],
                )
                .await?;
                Ok(row.map(|r| r.i64("enabled")).transpose()?.unwrap_or(0) != 0)
            })
        })
    }
    /// Removes an account's authenticator without a code. Returns whether it had one.
    pub(crate) fn remove_authenticator(&self, user: UserId) -> Result<bool> {
        self.store.with_transaction(move |tx| {
            Box::pin(async move {
                lock_user(tx, user).await?;
                let removed = tx
                    .execute(
                        "DELETE FROM account_authenticator WHERE user_id={}",
                        &[SqlArg::Text(user.to_string())],
                    )
                    .await?;
                Ok(removed > 0)
            })
        })
    }
    pub fn begin_authenticator(&self, actor: &ActorContext, password: &str) -> Result<Enrollment> {
        let owner = self.verify_owner_password(actor, password)?;
        let store = self.store.clone();
        self.store.with_transaction(move|tx|{let owner=owner.clone();let store=store.clone();Box::pin(async move {
            store.verify_owner_in(tx,&owner).await?;
            lock_user(tx,owner.user_id).await?;
            let id=SqlArg::Text(owner.user_id.to_string());
            let row=SqlRuntime::fetch_optional(SqlExec::Tx(tx),"SELECT enabled FROM account_authenticator WHERE user_id={}",std::slice::from_ref(&id)).await?;
            if row.map(|r|r.i64("enabled")).transpose()?.unwrap_or(0)!=0 {bail!("Two-step verification is already enabled.");}
            let seed=random::<20>()?;
            let sealed=seal(tx,owner.user_id,&seed).await?;
            let mut codes=Vec::new(); let mut digests=Vec::new();
            for _ in 0..8 {
                let text=BASE32_NOPAD.encode(&random::<10>()?);
                digests.push(blake3::hash(text.as_bytes()).to_hex().to_string());
                codes.push(format!("{}-{}-{}-{}",&text[..4],&text[4..8],&text[8..12],&text[12..]));
            }
            tx.execute("DELETE FROM account_authenticator WHERE user_id={}",std::slice::from_ref(&id)).await?;
            tx.execute("INSERT INTO account_authenticator(user_id,sealed_seed,recovery_digests,enrollment_session,expires_at_ms) VALUES ({},{},{},{},{})",
                &[id,SqlArg::Text(sealed),SqlArg::Text(serde_json::to_string(&digests)?),SqlArg::Text(owner.session_id.to_string()),SqlArg::I64(TimestampMs::now().0 as i64+600_000)]).await?;
            Ok(Enrollment{secret:BASE32_NOPAD.encode(&seed),recovery_codes:codes})
        })})
    }
    pub fn confirm_authenticator(
        &self,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        let owner = self.verify_owner_password(actor, password)?;
        let store = self.store.clone();
        self.store.with_transaction(move |tx| {
            let owner = owner.clone();
            let store = store.clone();
            let code = code.clone();
            Box::pin(async move {
                store.verify_owner_in(tx, &owner).await?;
                if let Err(e) = verify(
                    tx,
                    owner.user_id,
                    Some(&code),
                    Purpose::Confirm(owner.session_id),
                )
                .await?
                {
                    return Ok(Err(e));
                }
                tx.execute(
                    "UPDATE account_authenticator SET enabled=1 WHERE user_id={}",
                    &[SqlArg::Text(owner.user_id.to_string())],
                )
                .await?;
                store
                    .revoke_sessions_for_user_in(tx, owner.user_id, Some(owner.session_id))
                    .await?;
                Ok(Ok(()))
            })
        })??;
        Ok(())
    }
    pub fn disable_authenticator(
        &self,
        actor: &ActorContext,
        password: &str,
        code: String,
    ) -> Result<()> {
        let user = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to manage two-step verification."))?;
        let session = actor
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("A signed-in session is required."))?
            .id;
        let credential = self
            .store
            .password_credential_for_user(user)?
            .ok_or_else(|| anyhow!("Invalid current password."))?;
        verify_secret(password, &credential.password_hash)
            .map_err(|_| anyhow!("Invalid current password."))?;
        self.store.with_transaction(move|tx|{let hash=credential.password_hash.clone();let code=code.clone();Box::pin(async move {
            lock_user(tx,user).await?;
            let current=SqlRuntime::fetch_optional(SqlExec::Tx(tx),"SELECT s.session_id FROM sessions s JOIN password_credentials p ON p.user_id=s.user_id WHERE s.user_id={} AND s.session_id={} AND s.revoked_at_ms IS NULL AND p.password_hash={}",&[SqlArg::Text(user.to_string()),SqlArg::Text(session.to_string()),SqlArg::Text(hash)]).await?;
            if current.is_none(){bail!("Account or session changed. Sign in again.");}
            if let Err(e)=verify(tx,user,Some(&code),Purpose::Disable).await?{return Ok(Err(e));}
            tx.execute("DELETE FROM account_authenticator WHERE user_id={}",&[SqlArg::Text(user.to_string())]).await?;
            Ok(Ok(()))
        })})??;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc_6238_sha1_six_digit_values() {
        let key = b"12345678901234567890";
        assert_eq!(token(key, 59 / 30), "287082");
        assert_eq!(token(key, 1111111109 / 30), "081804");
        assert_eq!(token(key, 20000000000 / 30), "353130");
    }
}
