create table plugin_repositories (
    repository_position integer primary key,
    name text null,
    url text null,
    enabled integer not null
);
