create table if not exists library_root_paths (
    library_root_id text not null,
    path text not null,
    position_index bigint not null,
    primary key (library_root_id, path),
    foreign key (library_root_id) references library_roots(library_root_id) on delete cascade
);

create unique index if not exists idx_library_root_paths_path
    on library_root_paths(path);

create index if not exists idx_library_root_paths_root_position
    on library_root_paths(library_root_id, position_index, path);

insert into library_root_paths (library_root_id, path, position_index)
select library_root_id, path, 0
from library_roots
on conflict do nothing;
