CREATE TABLE library_external_videos (
    library_root_id TEXT NOT NULL REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    video_id TEXT NOT NULL CHECK(length(video_id) = 11),
    title TEXT NOT NULL,
    PRIMARY KEY (library_root_id, video_id)
);
