create table if not exists collections (
    collection_id text primary key,
    name text not null,
    owner_user_id text not null,
    parent_id text null,
    is_locked boolean not null default false,
    created_at_ms bigint not null,
    updated_at_ms bigint not null
);

create index if not exists idx_collections_owner
    on collections(owner_user_id, updated_at_ms desc, collection_id);

create table if not exists collection_items (
    collection_id text not null,
    item_id text not null,
    position_index bigint not null,
    added_by_user_id text not null,
    added_at_ms bigint not null,
    primary key (collection_id, item_id)
);

create index if not exists idx_collection_items_collection_position
    on collection_items(collection_id, position_index, item_id);
