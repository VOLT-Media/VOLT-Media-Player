CREATE TABLE user_profile_settings (
    user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
    age_group TEXT NOT NULL DEFAULT 'adult' CHECK(age_group IN ('adult','older_teen','younger_teen','kid')),
    pin_hash TEXT,
    revision BIGINT NOT NULL DEFAULT 0,
    failed_attempts BIGINT NOT NULL DEFAULT 0,
    locked_until_ms BIGINT NOT NULL DEFAULT 0
);
CREATE TABLE device_profile_unlocks (
    device_id TEXT PRIMARY KEY REFERENCES devices(device_id) ON DELETE CASCADE,
    user_id TEXT REFERENCES users(user_id) ON DELETE CASCADE,
    profile_revision BIGINT NOT NULL DEFAULT 0
);
