-- Player cards repeatedly resolve available sources by owner.
CREATE INDEX IF NOT EXISTS idx_media_sources_owner_availability
    ON media_sources (owner_kind, owner_id, availability_status);
