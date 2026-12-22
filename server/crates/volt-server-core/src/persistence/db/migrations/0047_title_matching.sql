CREATE TABLE title_metadata_overrides (
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    match_namespace TEXT NULL,
    match_value TEXT NULL,
    locked_fields TEXT NOT NULL DEFAULT '',
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (owner_kind, owner_id)
);

CREATE TABLE metadata_provider_credentials (
    provider_key TEXT PRIMARY KEY,
    credential TEXT NOT NULL,
    updated_at_ms BIGINT NOT NULL
);

CREATE TABLE people (
    person_id TEXT PRIMARY KEY,
    tmdb_id BIGINT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    biography TEXT NULL,
    profile_path TEXT NULL,
    birthday TEXT NULL,
    deathday TEXT NULL,
    birthplace TEXT NULL,
    details_fetched_at_ms BIGINT NULL,
    updated_at_ms BIGINT NOT NULL
);

CREATE TABLE title_credits (
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    credit_kind TEXT NOT NULL CHECK (credit_kind IN ('cast', 'crew')),
    position BIGINT NOT NULL,
    person_id TEXT NOT NULL REFERENCES people(person_id) ON DELETE CASCADE,
    character_name TEXT NULL,
    job TEXT NULL,
    PRIMARY KEY (owner_kind, owner_id, credit_kind, position)
);
CREATE INDEX title_credits_person_idx ON title_credits(person_id);

CREATE TABLE title_credit_state (
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    fetched_at_ms BIGINT NOT NULL,
    PRIMARY KEY (owner_kind, owner_id)
);
