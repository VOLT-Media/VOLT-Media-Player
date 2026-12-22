-- Files a person asked to keep on a phone or tablet. The id is the unguessable link the
-- app downloads from, so a download survives a server restart.
CREATE TABLE offline_downloads (
    download_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    media_source_id TEXT NOT NULL REFERENCES media_sources(media_source_id) ON DELETE CASCADE,
    item_ref TEXT NOT NULL,
    plan_json TEXT NOT NULL,
    -- Names the file made for this download; empty when it is the library's own file.
    prepared_key TEXT,
    created_at_ms BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL
);
CREATE INDEX offline_downloads_user_idx ON offline_downloads(user_id);
CREATE INDEX offline_downloads_prepared_idx ON offline_downloads(prepared_key);
CREATE INDEX offline_downloads_expiry_idx ON offline_downloads(expires_at_ms);
