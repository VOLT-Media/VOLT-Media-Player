create table if not exists search_documents (
    document_id text primary key,
    owner_kind text not null,
    section_kind text not null,
    resource_id text not null,
    title text not null,
    subtitle text null,
    library_ids_json text not null,
    ranking_priority integer not null,
    payload_json text not null,
    updated_at_ms integer not null
);

create table if not exists search_changes (
    change_id integer primary key autoincrement,
    document_id text not null,
    change_kind text not null,
    occurred_at_ms integer not null
);

create table if not exists search_sync_state (
    singleton_id integer primary key check (singleton_id = 1),
    last_applied_change_id integer not null,
    last_observed_event_sequence integer not null,
    last_successful_sync_at_ms integer null,
    last_error_code text null,
    last_error_summary text null
);

create table if not exists search_generation (
    singleton_id integer primary key check (singleton_id = 1),
    active_generation_id integer not null,
    schema_version integer not null,
    last_successful_rebuild_at_ms integer null
);

create index if not exists idx_search_changes_change_id
    on search_changes(change_id);

create index if not exists idx_search_changes_document_id
    on search_changes(document_id);

insert into search_sync_state (
    singleton_id,
    last_applied_change_id,
    last_observed_event_sequence,
    last_successful_sync_at_ms,
    last_error_code,
    last_error_summary
)
values (1, 0, 0, null, null, null)
on conflict(singleton_id) do nothing;

insert into search_generation (
    singleton_id,
    active_generation_id,
    schema_version,
    last_successful_rebuild_at_ms
)
values (1, 0, 1, null)
on conflict(singleton_id) do nothing;
