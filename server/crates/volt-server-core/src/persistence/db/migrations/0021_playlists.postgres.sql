create table if not exists playlists (
    playlist_id text primary key,
    name text not null,
    owner_user_id text not null,
    media_type text null,
    open_access boolean not null default false,
    created_at_ms bigint not null,
    updated_at_ms bigint not null
);

create index if not exists idx_playlists_owner
    on playlists(owner_user_id, updated_at_ms desc, playlist_id);

create table if not exists playlist_items (
    playlist_item_id text primary key,
    playlist_id text not null,
    item_id text not null,
    position_index bigint not null,
    added_by_user_id text not null,
    added_at_ms bigint not null
);

create index if not exists idx_playlist_items_playlist_position
    on playlist_items(playlist_id, position_index, playlist_item_id);

create table if not exists playlist_shares (
    playlist_id text not null,
    user_id text not null,
    can_edit boolean not null default false,
    created_at_ms bigint not null,
    updated_at_ms bigint not null,
    primary key (playlist_id, user_id)
);

create index if not exists idx_playlist_shares_user
    on playlist_shares(user_id, playlist_id);
