create table if not exists display_preferences (
    user_id text not null,
    display_preferences_id text not null,
    client text not null,
    view_type text null,
    sort_by text not null,
    index_by text null,
    remember_indexing integer not null default 0,
    primary_image_height integer not null,
    primary_image_width integer not null,
    custom_prefs text not null,
    scroll_direction text not null,
    show_backdrop integer not null default 1,
    remember_sorting integer not null default 0,
    sort_order text not null,
    show_sidebar integer not null default 1,
    updated_at_ms integer not null,
    primary key (user_id, display_preferences_id, client)
);

create index if not exists idx_display_preferences_user
    on display_preferences(user_id, client, display_preferences_id);
