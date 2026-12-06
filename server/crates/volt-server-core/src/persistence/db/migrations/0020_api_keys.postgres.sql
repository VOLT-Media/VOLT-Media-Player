create table api_keys (
    id bigserial primary key,
    app_name text not null,
    access_token text not null unique,
    created_at_ms bigint not null,
    last_activity_at_ms bigint not null
);
