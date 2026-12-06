create table if not exists user_item_data (
    user_id text not null,
    item_kind text not null,
    item_id text not null,
    is_favorite boolean not null default false,
    played boolean not null default false,
    play_count bigint not null default 0,
    last_played_at_ms bigint null,
    updated_at_ms bigint not null,
    primary key (user_id, item_kind, item_id)
);

create index if not exists idx_user_item_data_user_favorites
    on user_item_data(user_id, is_favorite, item_kind, item_id);

create index if not exists idx_user_item_data_user_played
    on user_item_data(user_id, played, item_kind, item_id);
