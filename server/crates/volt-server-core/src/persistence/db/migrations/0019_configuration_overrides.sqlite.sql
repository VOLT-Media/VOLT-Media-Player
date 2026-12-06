create table configuration_overrides (
    section_key text primary key,
    value_json text not null,
    updated_at_ms integer not null
);
