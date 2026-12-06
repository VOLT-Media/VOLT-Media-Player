-- Recommendation state is server-owned. Raw history expires after 90 days;
-- per-user caps and compact preference rollups are maintained by the domain job.
CREATE TABLE recommendation_titles (
    item_ref text primary key, library_id text not null, kind text not null,
    source_updated_at_ms bigint not null, added_at_ms bigint not null,
    quality double precision not null, data_json text not null
);
CREATE INDEX idx_rec_titles_library_new ON recommendation_titles(library_id, added_at_ms DESC);
CREATE INDEX idx_rec_titles_library_quality ON recommendation_titles(library_id, quality DESC);
CREATE TABLE recommendation_features (
    feature text not null, item_ref text not null references recommendation_titles(item_ref) on delete cascade,
    weight double precision not null, primary key(feature,item_ref)
);
CREATE INDEX idx_rec_features_item ON recommendation_features(item_ref);
CREATE TABLE recommendation_profiles (
    user_id text primary key references users(user_id) on delete cascade,
    data_json text not null, updated_at_ms bigint not null
);
CREATE TABLE recommendation_history (
    user_id text not null references users(user_id) on delete cascade,
    item_ref text not null, data_json text not null, last_at_ms bigint not null,
    primary key(user_id,item_ref)
);
CREATE INDEX idx_rec_history_user_time ON recommendation_history(user_id,last_at_ms DESC);
CREATE TABLE recommendation_watch (
    user_id text not null references users(user_id) on delete cascade,
    session_id text not null, item_ref text not null, data_json text not null, updated_at_ms bigint not null,
    primary key(user_id,session_id)
);
CREATE INDEX idx_rec_watch_time ON recommendation_watch(updated_at_ms);
CREATE INDEX idx_rec_watch_resume ON recommendation_watch(user_id,item_ref,updated_at_ms DESC);
CREATE TABLE recommendation_events (
    user_id text not null references users(user_id) on delete cascade,
    event_id text not null, occurred_at_ms bigint not null, data_json text not null,
    processed integer not null default 0,
    primary key(user_id,event_id)
);
CREATE INDEX idx_rec_events_user_time ON recommendation_events(user_id,occurred_at_ms DESC);
CREATE TABLE recommendation_requests (
    request_id text primary key, user_id text not null references users(user_id) on delete cascade,
    created_at_ms bigint not null, data_json text not null
);
CREATE INDEX idx_rec_requests_user_time ON recommendation_requests(user_id,created_at_ms DESC);
CREATE TABLE recommendation_outcomes (
    user_id text not null references users(user_id) on delete cascade,
    request_id text not null, item_ref text not null, model_version text not null,
    shown_at_ms bigint not null, clicked integer not null default 0,
    played integer not null default 0, completed integer not null default 0,
    ignored integer not null default 0, watch_fraction double precision not null default 0,
    data_json text not null, primary key(user_id,request_id,item_ref)
);
CREATE INDEX idx_rec_outcomes_user_time ON recommendation_outcomes(user_id,shown_at_ms DESC);
CREATE INDEX idx_rec_outcomes_attribution ON recommendation_outcomes(user_id,item_ref,shown_at_ms DESC);
CREATE TABLE recommendation_metrics (
    user_id text not null references users(user_id) on delete cascade,
    model_version text not null, day_number bigint not null, data_json text not null,
    primary key(user_id,model_version,day_number)
);
CREATE TABLE recommendation_models (version text primary key, data_json text not null, created_at_ms bigint not null);
CREATE TABLE recommendation_state (state_key text primary key, value_json text not null);
