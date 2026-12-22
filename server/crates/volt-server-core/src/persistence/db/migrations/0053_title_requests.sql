-- Movies and shows that people ask the owner for. Everybody who wants the same title
-- shares one request.
CREATE TABLE title_requests (
    request_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('movie', 'series')),
    title TEXT NOT NULL,
    year BIGINT NULL,
    overview TEXT NULL,
    poster_url TEXT NULL,
    state TEXT NOT NULL CHECK (state IN ('waiting', 'approved', 'declined', 'arrived')),
    reason TEXT NULL,
    -- Passing it on to Radarr or Sonarr. Empty when nobody asked for that.
    send_state TEXT NULL CHECK (send_state IN ('waiting', 'sent', 'failed')),
    send_note TEXT NULL,
    send_attempts BIGINT NOT NULL DEFAULT 0,
    next_send_at_ms BIGINT NULL,
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL
);
CREATE INDEX title_requests_state_idx ON title_requests(state, updated_at_ms);
CREATE INDEX title_requests_send_idx ON title_requests(send_state, next_send_at_ms);

-- The title's ids in outside databases, which find it again in a library.
CREATE TABLE title_request_refs (
    kind TEXT NOT NULL,
    namespace TEXT NOT NULL,
    value TEXT NOT NULL,
    request_id TEXT NOT NULL REFERENCES title_requests(request_id) ON DELETE CASCADE,
    PRIMARY KEY (kind, namespace, value)
);
CREATE INDEX title_request_refs_request_idx ON title_request_refs(request_id);

-- arrived_at_ms is set once this person has been told that they can watch it.
CREATE TABLE title_request_people (
    request_id TEXT NOT NULL REFERENCES title_requests(request_id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    asked_at_ms BIGINT NOT NULL,
    item_id TEXT NULL,
    arrived_at_ms BIGINT NULL,
    PRIMARY KEY (request_id, user_id)
);
CREATE INDEX title_request_people_user_idx ON title_request_people(user_id);

-- The owner's own Radarr (for movies) and Sonarr (for shows).
CREATE TABLE title_request_services (
    kind TEXT PRIMARY KEY CHECK (kind IN ('movie', 'series')),
    url TEXT NOT NULL,
    api_key TEXT NOT NULL,
    allow_home_network BIGINT NOT NULL CHECK (allow_home_network IN (0, 1)),
    quality_profile_id BIGINT NOT NULL,
    root_folder TEXT NOT NULL,
    monitor TEXT NOT NULL,
    search_now BIGINT NOT NULL CHECK (search_now IN (0, 1)),
    updated_at_ms BIGINT NOT NULL
);

ALTER TABLE notification_preferences
    ADD COLUMN requests BIGINT NOT NULL DEFAULT 1 CHECK (requests IN (0, 1));
