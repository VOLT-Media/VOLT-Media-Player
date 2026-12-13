ALTER TABLE movies ADD COLUMN release_date TEXT NULL;

UPDATE ingest_candidates SET metadata_status = 'pending'
WHERE ingest_status != 'unavailable' AND library_root_id IN (
    SELECT library_root_id FROM library_roots WHERE collection_type = 'youtube'
);
