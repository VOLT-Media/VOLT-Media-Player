-- The version of a movie or episode each person last picked. It disappears with the file.
CREATE TABLE playback_version_choices (
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    item_kind TEXT NOT NULL CHECK (item_kind IN ('movie', 'episode')),
    item_id TEXT NOT NULL,
    media_source_id TEXT NOT NULL REFERENCES media_sources(media_source_id) ON DELETE CASCADE,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (user_id, item_kind, item_id)
);
CREATE INDEX playback_version_choices_source_idx ON playback_version_choices(media_source_id);
