create table if not exists trickplay_artifacts (
    media_source_id text not null,
    width bigint not null,
    source_revision text not null,
    status text not null,
    height bigint not null,
    tile_width bigint not null,
    tile_height bigint not null,
    interval_ms bigint not null,
    thumbnail_count bigint not null,
    tile_count bigint not null,
    output_dir text not null,
    failure_summary text null,
    updated_at_ms bigint not null,
    failed_at_ms bigint null,
    primary key (media_source_id, width),
    foreign key (media_source_id) references media_sources(media_source_id) on delete cascade
);

create index if not exists idx_trickplay_artifacts_status_updated_at_ms
    on trickplay_artifacts(status, updated_at_ms asc);
