-- Plugins the owner installed, with their code, so that a backup holds them too.
CREATE TABLE installed_plugins (
    plugin_id TEXT PRIMARY KEY,
    manifest_json TEXT NOT NULL,
    -- WebAssembly, as Base64.
    code TEXT NOT NULL,
    enabled BIGINT NOT NULL CHECK (enabled IN (0, 1)),
    installed_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL
);

-- What each plugin remembers. The values are JSON.
CREATE TABLE plugin_data (
    plugin_id TEXT NOT NULL REFERENCES installed_plugins(plugin_id) ON DELETE CASCADE,
    data_key TEXT NOT NULL,
    data_value TEXT NOT NULL,
    PRIMARY KEY (plugin_id, data_key)
);

ALTER TABLE notification_preferences
    ADD COLUMN plugins BIGINT NOT NULL DEFAULT 1 CHECK (plugins IN (0, 1));
