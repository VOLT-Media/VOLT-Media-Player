CREATE TABLE media_segments (
    segment_id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL,
    segment_type TEXT NOT NULL CHECK (segment_type IN ('Unknown','Commercial','Preview','Recap','Outro','Intro')),
    start_ms BIGINT NOT NULL CHECK (start_ms >= 0),
    end_ms BIGINT NOT NULL,
    detection_source TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    CHECK (end_ms > start_ms)
);
CREATE INDEX media_segments_item_idx ON media_segments(item_id);
CREATE TABLE media_segment_analysis (
    item_id TEXT PRIMARY KEY,
    source_signature TEXT NOT NULL,
    analyzed_at_ms BIGINT NOT NULL
);
