alter table playback_sessions
    add column is_paused integer not null default 0;
alter table playback_sessions
    add column is_muted integer not null default 0;
alter table playback_sessions
    add column volume_level integer null;
