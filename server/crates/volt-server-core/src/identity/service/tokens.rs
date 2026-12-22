use argon2::Argon2;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use super::*;

impl IdentityService {
    pub fn session_authentication_payload(
        &self,
        authenticated: AuthenticatedActor,
    ) -> SessionAuthenticationPayload {
        SessionAuthenticationPayload {
            viewer: authenticated.session.viewer,
            access: authenticated.actor.viewer_access(),
            session: authenticated.session.session,
            access_token: authenticated.session.access_token,
            refresh_token: authenticated.session.refresh_token,
            access_token_expires_at: authenticated.session.access_token_expires_at,
        }
    }

    pub(super) fn issue_token_bundle(
        &self,
        user: &UserProfile,
        session: &SessionSummary,
    ) -> Result<TokenBundle> {
        let (access_token, access_token_expires_at) = self.issue_access_token(user, session)?;
        let refresh_token = new_refresh_token();
        Ok(TokenBundle {
            access_token,
            refresh_token,
            access_token_expires_at,
        })
    }

    pub(super) fn issue_access_token(
        &self,
        user: &UserProfile,
        session: &SessionSummary,
    ) -> Result<(String, TimestampMs)> {
        self.issue_access_token_for(user, session, ACCESS_TOKEN_TTL_SECS * 1000)
    }

    /// An access token for apps that cannot renew one, such as Jellyfin apps: it lasts as
    /// long as a sign-in may. Signing out or changing the password still ends it at once,
    /// because every request checks the session.
    pub fn issue_lasting_access_token(
        &self,
        user: &UserProfile,
        session: &SessionSummary,
    ) -> Result<String> {
        self.issue_access_token_for(user, session, REFRESH_SESSION_MAX_LIFETIME_MS)
            .map(|(token, _)| token)
    }

    fn issue_access_token_for(
        &self,
        user: &UserProfile,
        session: &SessionSummary,
        lifetime_ms: u64,
    ) -> Result<(String, TimestampMs)> {
        let issued_at_ms = TimestampMs::now();
        let issued_at = (issued_at_ms.0 / 1000) as usize;
        let expires_at_ms = TimestampMs(issued_at_ms.0 + lifetime_ms);
        let expires_at = (expires_at_ms.0 / 1000) as usize;
        let claims = AccessTokenClaims {
            sub: user.id.to_string(),
            sid: session.id.to_string(),
            did: session.device_id.to_string(),
            exp: expires_at,
            iat: issued_at,
            iat_ms: Some(issued_at_ms.0),
            jti: Uuid::now_v7().to_string(),
            iss: JWT_ISSUER.to_string(),
            aud: JWT_AUDIENCE.to_string(),
            role: user.role,
        };
        let signing_key = self.jwt_signing_key()?;
        let access_token = encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(&signing_key),
        )?;
        Ok((access_token, expires_at_ms))
    }

    pub(super) fn authenticated_session(
        &self,
        actor: &ActorContext,
        token_bundle: TokenBundle,
    ) -> Result<AuthenticatedSession> {
        let viewer = actor
            .user_account()
            .ok_or_else(|| anyhow!("authenticated user required"))?;
        let session = actor
            .session
            .clone()
            .ok_or_else(|| anyhow!("authenticated session required"))?;
        Ok(AuthenticatedSession {
            viewer,
            policy: actor.user_policy(),
            session,
            access_token: token_bundle.access_token,
            refresh_token: token_bundle.refresh_token,
            access_token_expires_at: token_bundle.access_token_expires_at,
        })
    }

    pub(super) fn required_user(&self, user_id: UserId) -> Result<StoredUser> {
        self.store
            .find_user_by_id(user_id)?
            .ok_or_else(|| anyhow!("user not found"))
    }

    pub(super) fn cached_or_stored_password_credential(
        &self,
        user_id: UserId,
    ) -> Result<Option<PasswordCredentialRecord>> {
        if let Some(cached) = read_lock(&self.password_credential_cache)
            .get(&user_id)
            .cloned()
        {
            return Ok(Some(cached));
        }

        let stored = self.store.password_credential_for_user(user_id)?;
        if let Some(credential) = stored.clone() {
            self.set_cached_password_credential(user_id, credential)?;
        }
        Ok(stored)
    }

    pub(super) fn cached_or_stored_jwt_signing_seed(&self) -> Result<String> {
        if let Some(cached) = read_lock(&self.jwt_signing_seed_cache).clone() {
            return Ok(cached);
        }

        let stored = self.store.jwt_signing_seed()?;
        let mut cache = write_lock(&self.jwt_signing_seed_cache);
        Ok(cache.get_or_insert(stored).clone())
    }

    pub(super) fn refresh_cached_password_credential(&self, user_id: UserId) -> Result<()> {
        match self.store.password_credential_for_user(user_id)? {
            Some(credential) => self.set_cached_password_credential(user_id, credential),
            None => self.invalidate_cached_password_credential(user_id),
        }
    }

    pub(super) fn set_cached_password_credential(
        &self,
        user_id: UserId,
        credential: PasswordCredentialRecord,
    ) -> Result<()> {
        write_lock(&self.password_credential_cache).insert(user_id, credential);
        Ok(())
    }

    pub(super) fn set_cached_jwt_signing_seed(&self, seed: String) -> Result<()> {
        *write_lock(&self.jwt_signing_seed_cache) = Some(seed);
        Ok(())
    }

    pub(super) fn jwt_signing_key(&self) -> Result<Vec<u8>> {
        let seed = self.cached_or_stored_jwt_signing_seed()?;
        Ok(derive_signing_key(&seed))
    }

    pub(super) fn invalidate_cached_password_credential(&self, user_id: UserId) -> Result<()> {
        write_lock(&self.password_credential_cache).remove(&user_id);
        Ok(())
    }

    pub(super) fn refresh_token_expires_at(
        &self,
        session_created_at: TimestampMs,
        refreshed_at: TimestampMs,
    ) -> Result<TimestampMs> {
        let absolute_expiry = TimestampMs(
            session_created_at
                .0
                .saturating_add(REFRESH_SESSION_MAX_LIFETIME_MS),
        );
        if refreshed_at >= absolute_expiry {
            return Err(IdentityAuthError::SessionRefreshWindowExpired.into());
        }

        Ok(TimestampMs(
            refreshed_at
                .0
                .saturating_add(REFRESH_TOKEN_TTL_MS)
                .min(absolute_expiry.0),
        ))
    }

    pub(super) fn ensure_access_token_is_current(
        &self,
        claims: &AccessTokenClaims,
        credential: &PasswordCredentialRecord,
    ) -> Result<()> {
        if credential.updated_at > access_token_issued_at(claims) {
            return Err(IdentityAuthError::AccessTokenNoLongerValid.into());
        }
        Ok(())
    }

    pub(super) fn ensure_session_allowed(
        &self,
        stored_user: &StoredUser,
        request_is_remote: bool,
    ) -> Result<()> {
        if self.store.must_change_password(stored_user.user.id)? { return Err(super::PasswordChangeRequired.into()); }
        if stored_user.user.disabled {
            return Err(IdentityAuthError::UserDisabled.into());
        }
        if request_is_remote && !stored_user.policy.remote_access_allowed {
            return Err(IdentityAuthError::RemoteAccessDenied.into());
        }
        if let Some(limit) = stored_user.policy.max_active_sessions {
            if self.store.active_session_count(stored_user.user.id)? >= limit {
                return Err(IdentityAuthError::MaxActiveSessionsExceeded.into());
            }
        }
        Ok(())
    }

    pub(super) fn ensure_refresh_allowed(
        &self,
        stored_user: &StoredUser,
        session: SessionSummary,
        request_is_remote: bool,
    ) -> Result<()> {
        self.ensure_existing_session_allowed(stored_user, session, request_is_remote)?;
        if let Some(limit) = stored_user.policy.max_active_sessions {
            if self.store.active_session_count(stored_user.user.id)? > limit {
                return Err(IdentityAuthError::MaxActiveSessionsExceeded.into());
            }
        }
        Ok(())
    }

    pub(super) fn ensure_existing_session_allowed(
        &self,
        stored_user: &StoredUser,
        session: SessionSummary,
        request_is_remote: bool,
    ) -> Result<()> {
        if session.revoked {
            return Err(IdentityAuthError::SessionRevoked.into());
        }
        if self.store.must_change_password(stored_user.user.id)? { return Err(super::PasswordChangeRequired.into()); }
        if stored_user.user.disabled {
            return Err(IdentityAuthError::UserDisabled.into());
        }
        if request_is_remote && !stored_user.policy.remote_access_allowed {
            return Err(IdentityAuthError::RemoteAccessDenied.into());
        }
        Ok(())
    }
}

pub(crate) fn hash_secret(secret: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(secret.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| anyhow!(error.to_string()))
}

pub(crate) fn verify_secret(secret: &str, password_hash: &str) -> Result<()> {
    let parsed_hash =
        PasswordHash::new(password_hash).map_err(|error| anyhow!(error.to_string()))?;
    Argon2::default()
        .verify_password(secret.as_bytes(), &parsed_hash)
        .map_err(|error| anyhow!(error.to_string()))
}

pub(super) fn refresh_token_id(token: &str) -> Result<String> {
    token
        .split('.')
        .next()
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("invalid refresh token"))
}

/// Marks refresh-token hashes stored as SHA-256. Older rows hold Argon2 hashes.
const SHA256_REFRESH_HASH_PREFIX: &str = "sha256$";

/// A new refresh token: a public id, then 256 random bits. The secret is a random
/// key rather than a password, so a plain SHA-256 hash protects it at rest (as for
/// client tokens). Argon2 made every page load wait on two deliberately slow hashes.
pub(super) fn new_refresh_token() -> String {
    let mut secret = [0_u8; 32];
    OsRng.fill_bytes(&mut secret);
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}.{secret}", Uuid::now_v7())
}

pub(super) fn refresh_token_hash(token: &str) -> Result<(String, String)> {
    let digest: String = Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((refresh_token_id(token)?, format!("{SHA256_REFRESH_HASH_PREFIX}{digest}")))
}

/// Checks a presented refresh token against its stored hash, in either format.
pub(super) fn verify_refresh_token(token: &str, stored_hash: &str) -> Result<()> {
    let Some(expected) = stored_hash.strip_prefix(SHA256_REFRESH_HASH_PREFIX) else {
        return verify_secret(token, stored_hash);
    };
    let (_, presented) = refresh_token_hash(token)?;
    let presented = &presented[SHA256_REFRESH_HASH_PREFIX.len()..];
    if bool::from(presented.as_bytes().ct_eq(expected.as_bytes())) {
        Ok(())
    } else {
        Err(anyhow!("invalid refresh token"))
    }
}

pub(super) fn authentication_method_to_label(value: AuthenticationMethod) -> &'static str {
    match value {
        AuthenticationMethod::LocalPassword => "local_password",
        AuthenticationMethod::RefreshToken => "refresh_token",
        AuthenticationMethod::SessionToken => "session_token",
        AuthenticationMethod::System => "system",
    }
}

fn derive_signing_key(server_seed: &str) -> Vec<u8> {
    let mut digest = Sha256::new();
    digest.update(server_seed.as_bytes());
    digest.finalize().to_vec()
}

fn access_token_issued_at(claims: &AccessTokenClaims) -> TimestampMs {
    TimestampMs(
        claims
            .iat_ms
            .unwrap_or_else(|| (claims.iat as u64).saturating_mul(1000)),
    )
}

#[cfg(test)]
mod refresh_token_tests {
    use super::*;

    #[test]
    fn new_refresh_tokens_verify_with_the_fast_hash_and_reject_others() -> Result<()> {
        let token = new_refresh_token();
        let (id, hash) = refresh_token_hash(&token)?;
        assert_eq!(token.split('.').next(), Some(id.as_str()));
        assert_eq!(token.split('.').nth(1).map(str::len), Some(64));
        assert!(hash.starts_with(SHA256_REFRESH_HASH_PREFIX));
        verify_refresh_token(&token, &hash)?;
        assert!(verify_refresh_token(&new_refresh_token(), &hash).is_err());
        Ok(())
    }

    #[test]
    fn refresh_tokens_stored_with_argon2_still_verify() -> Result<()> {
        let token = new_refresh_token();
        let legacy = hash_secret(&token)?;
        verify_refresh_token(&token, &legacy)?;
        assert!(verify_refresh_token("other.token", &legacy).is_err());
        Ok(())
    }
}
