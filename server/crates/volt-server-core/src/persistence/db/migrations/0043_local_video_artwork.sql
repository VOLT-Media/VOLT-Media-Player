UPDATE movies SET poster_url = (
    SELECT '/artwork/local/source/' || MIN(s.media_source_id)
    FROM media_sources s
    WHERE s.owner_kind = 'movie' AND s.owner_id = movies.movie_id
      AND s.availability_status = 'available' AND s.probe_status = 'ready'
) WHERE NULLIF(poster_url, '') IS NULL;

UPDATE series SET poster_url = (
    SELECT '/artwork/local/source/' || MIN(s.media_source_id)
    FROM episodes e JOIN media_sources s ON s.owner_kind = 'episode' AND s.owner_id = e.episode_id
    WHERE e.series_id = series.series_id
      AND s.availability_status = 'available' AND s.probe_status = 'ready'
) WHERE NULLIF(poster_url, '') IS NULL;

UPDATE ingest_candidates SET metadata_status = 'pending'
WHERE ingest_status != 'unavailable' AND library_root_id IN (
    SELECT library_root_id FROM library_roots WHERE collection_type = 'youtube'
);
