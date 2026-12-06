CREATE TABLE account_authenticator (
    user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
    sealed_seed TEXT NOT NULL,
    recovery_digests TEXT NOT NULL,
    enrollment_session TEXT NOT NULL,
    enabled BIGINT NOT NULL DEFAULT 0,
    expires_at_ms BIGINT NOT NULL,
    last_step BIGINT NOT NULL DEFAULT -1,
    failed_attempts BIGINT NOT NULL DEFAULT 0,
    locked_until_ms BIGINT NOT NULL DEFAULT 0
);
