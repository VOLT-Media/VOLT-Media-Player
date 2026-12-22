-- Files whose title has been announced as new. A file is announced once, even when its
-- title is matched again later. item_id is empty for files that had no match yet.
CREATE TABLE title_announcements (
    media_source_id TEXT PRIMARY KEY,
    library_root_id TEXT NOT NULL REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    item_kind TEXT NULL,
    item_id TEXT NULL,
    batch_id TEXT NULL,
    announced_at_ms BIGINT NOT NULL
);
CREATE INDEX title_announcements_item_idx ON title_announcements(item_kind, item_id);
CREATE INDEX title_announcements_batch_idx ON title_announcements(batch_id);

-- Libraries whose first import has finished. Until then new titles count as the import.
CREATE TABLE library_first_imports (
    library_root_id TEXT PRIMARY KEY REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    completed_at_ms BIGINT NOT NULL
);

-- Everything already in a library when the server is updated is old news.
INSERT INTO title_announcements (media_source_id, library_root_id, item_kind, item_id, batch_id, announced_at_ms)
    SELECT media_source_id, library_root_id, owner_kind, owner_id, NULL, 0 FROM media_sources;
INSERT INTO library_first_imports (library_root_id, completed_at_ms)
    SELECT DISTINCT library_root_id, 0 FROM media_sources;

CREATE TABLE server_problems (
    problem_key TEXT PRIMARY KEY,
    code TEXT NOT NULL,
    title TEXT NOT NULL,
    message TEXT NOT NULL,
    raised_at_ms BIGINT NOT NULL
);

CREATE TABLE notifications (
    notification_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    group_key TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    link TEXT NOT NULL,
    library_root_id TEXT NULL REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    item_ref TEXT NULL,
    detail_json TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    read_at_ms BIGINT NULL
);
CREATE INDEX notifications_user_idx ON notifications(user_id, updated_at_ms);
CREATE INDEX notifications_group_idx ON notifications(user_id, group_key);

CREATE TABLE notification_preferences (
    user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
    new_episodes TEXT NOT NULL CHECK (new_episodes IN ('off', 'following', 'all')),
    new_movies BIGINT NOT NULL CHECK (new_movies IN (0, 1)),
    recordings BIGINT NOT NULL CHECK (recordings IN (0, 1)),
    server_problems BIGINT NOT NULL CHECK (server_problems IN (0, 1)),
    updated_at_ms BIGINT NOT NULL
);

-- A person's own choice for one show. It wins over what they have watched.
CREATE TABLE notification_series (
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    series_id TEXT NOT NULL REFERENCES series(series_id) ON DELETE CASCADE,
    following BIGINT NOT NULL CHECK (following IN (0, 1)),
    PRIMARY KEY (user_id, series_id)
);

-- Where a person's alerts go besides the inbox. It works while its sign-in does.
-- web_push: target is the browser's push address. app: target is the hash of a secret
-- that lets a phone app collect new alerts, and nothing else.
CREATE TABLE notification_endpoints (
    endpoint_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('web_push', 'app')),
    target TEXT NOT NULL UNIQUE,
    p256dh TEXT NULL,
    auth_secret TEXT NULL,
    created_at_ms BIGINT NOT NULL,
    last_used_at_ms BIGINT NULL
);
CREATE INDEX notification_endpoints_user_idx ON notification_endpoints(user_id);

CREATE TABLE notification_deliveries (
    endpoint_id TEXT NOT NULL REFERENCES notification_endpoints(endpoint_id) ON DELETE CASCADE,
    notification_id TEXT NOT NULL REFERENCES notifications(notification_id) ON DELETE CASCADE,
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at_ms BIGINT NOT NULL,
    PRIMARY KEY (endpoint_id, notification_id)
);
CREATE INDEX notification_deliveries_due_idx ON notification_deliveries(next_attempt_at_ms);

CREATE TABLE notification_state (
    state_key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
