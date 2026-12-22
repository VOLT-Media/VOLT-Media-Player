-- Webhooks and Trakt. Both read the event log and remember how far they got.
CREATE TABLE integration_cursors (
    name TEXT PRIMARY KEY,
    sequence BIGINT NOT NULL
);

-- Plays that were announced as started and not yet as stopped.
CREATE TABLE integration_playback (
    playback_session_id TEXT PRIMARY KEY
        REFERENCES playback_sessions(playback_session_id) ON DELETE CASCADE,
    is_paused BIGINT NOT NULL DEFAULT 0 CHECK (is_paused IN (0, 1))
);

CREATE TABLE webhooks (
    webhook_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('json', 'discord', 'slack')),
    events_json TEXT NOT NULL,
    signing_secret TEXT NOT NULL,
    allow_home_network BIGINT NOT NULL CHECK (allow_home_network IN (0, 1)),
    enabled BIGINT NOT NULL CHECK (enabled IN (0, 1)),
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL
);

CREATE TABLE webhook_deliveries (
    delivery_id TEXT PRIMARY KEY,
    webhook_id TEXT NOT NULL REFERENCES webhooks(webhook_id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'delivered', 'failed')),
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at_ms BIGINT NOT NULL,
    response_status BIGINT NULL,
    error TEXT NULL,
    created_at_ms BIGINT NOT NULL,
    finished_at_ms BIGINT NULL
);
CREATE INDEX webhook_deliveries_due_idx ON webhook_deliveries(state, next_attempt_at_ms);
CREATE INDEX webhook_deliveries_history_idx ON webhook_deliveries(webhook_id, created_at_ms);

CREATE TABLE trakt_accounts (
    user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
    trakt_username TEXT NOT NULL,
    access_token TEXT NOT NULL,
    refresh_token TEXT NOT NULL,
    expires_at_ms BIGINT NOT NULL,
    needs_relink BIGINT NOT NULL DEFAULT 0 CHECK (needs_relink IN (0, 1)),
    scrobble BIGINT NOT NULL CHECK (scrobble IN (0, 1)),
    sync_watched BIGINT NOT NULL CHECK (sync_watched IN (0, 1)),
    remove_unwatched BIGINT NOT NULL CHECK (remove_unwatched IN (0, 1)),
    sync_ratings BIGINT NOT NULL CHECK (sync_ratings IN (0, 1)),
    failures BIGINT NOT NULL DEFAULT 0,
    retry_at_ms BIGINT NOT NULL DEFAULT 0,
    last_error TEXT NULL,
    next_sync_at_ms BIGINT NOT NULL DEFAULT 0,
    last_synced_at_ms BIGINT NULL,
    activity_marker TEXT NULL,
    linked_at_ms BIGINT NOT NULL
);

-- What VOLT and Trakt last agreed on, so that nothing is sent back and forth.
CREATE TABLE trakt_items (
    user_id TEXT NOT NULL REFERENCES trakt_accounts(user_id) ON DELETE CASCADE,
    item_kind TEXT NOT NULL,
    item_id TEXT NOT NULL,
    played_at_ms BIGINT NULL,
    ignore_until_ms BIGINT NULL,
    rating BIGINT NULL,
    PRIMARY KEY (user_id, item_kind, item_id)
);

CREATE TABLE trakt_queue (
    job_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES trakt_accounts(user_id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL
);
CREATE INDEX trakt_queue_order_idx ON trakt_queue(user_id, created_at_ms, job_id);
