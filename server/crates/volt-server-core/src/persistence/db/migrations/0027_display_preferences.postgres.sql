create table if not exists display_preferences (
    user_id text not null,
    display_preferences_id text not null,
    client text not null,
    view_type text null,
    sort_by text not null,
    index_by text null,
    remember_indexing boolean not null default false,
    primary_image_height bigint not null,
    primary_image_width bigint not null,
    custom_prefs jsonb not null,
    scroll_direction text not null,
    show_backdrop boolean not null default true,
    remember_sorting boolean not null default false,
    sort_order text not null,
    show_sidebar boolean not null default true,
    updated_at_ms bigint not null,
    primary key (user_id, display_preferences_id, client)
);

create index if not exists idx_display_preferences_user
    on display_preferences(user_id, client, display_preferences_id);
