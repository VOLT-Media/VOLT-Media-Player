alter table playback_sessions
    add column is_paused boolean not null default false;
alter table playback_sessions
    add column is_muted boolean not null default false;
alter table playback_sessions
    add column volume_level bigint null;
