create table plugin_repositories (
    repository_position bigint primary key,
    name text null,
    url text null,
    enabled boolean not null
);
