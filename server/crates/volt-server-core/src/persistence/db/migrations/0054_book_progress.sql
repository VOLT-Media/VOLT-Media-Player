-- How far each person is in a book or audiobook. Books are found by scanning folders and have no
-- table of their own: book_id comes from the library and the file's place inside it.
CREATE TABLE book_progress (
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    book_id TEXT NOT NULL,
    library_root_id TEXT NOT NULL REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    locator TEXT NOT NULL,
    fraction DOUBLE PRECISION NOT NULL,
    finished BOOLEAN NOT NULL,
    speed DOUBLE PRECISION,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (user_id, book_id)
);
CREATE INDEX book_progress_library_idx ON book_progress(library_root_id);
