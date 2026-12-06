create table if not exists trickplay_artifacts (
    media_source_id text not null,
    width integer not null,
    source_revision text not null,
    status text not null,
    height integer not null,
    tile_width integer not null,
    tile_height integer not null,
    interval_ms integer not null,
    thumbnail_count integer not null,
    tile_count integer not null,
    output_dir text not null,
    failure_summary text null,
    updated_at_ms integer not null,
    failed_at_ms integer null,
    primary key (media_source_id, width),
    foreign key (media_source_id) references media_sources(media_source_id) on delete cascade
);

create index if not exists idx_trickplay_artifacts_status_updated_at_ms
    on trickplay_artifacts(status, updated_at_ms asc);
