create table if not exists movie_genres (
    movie_id text not null,
    genre text not null,
    position_index integer not null,
    primary key (movie_id, genre),
    foreign key (movie_id) references movies(movie_id) on delete cascade
);

create index if not exists idx_movie_genres_genre
    on movie_genres(genre, movie_id);
