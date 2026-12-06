create table api_keys (
    id integer primary key autoincrement,
    app_name text not null,
    access_token text not null unique,
    created_at_ms integer not null,
    last_activity_at_ms integer not null
);
