create table if not exists movie_version_links (
    primary_movie_id text not null,
    alternate_movie_id text not null,
    media_source_id text primary key,
    created_at_ms integer not null,
    foreign key (primary_movie_id) references movies(movie_id) on delete cascade,
    foreign key (alternate_movie_id) references movies(movie_id) on delete cascade,
    foreign key (media_source_id) references media_sources(media_source_id) on delete cascade
);

create index if not exists idx_movie_version_links_primary
    on movie_version_links(primary_movie_id, alternate_movie_id);

create index if not exists idx_movie_version_links_alternate
    on movie_version_links(alternate_movie_id, primary_movie_id);
