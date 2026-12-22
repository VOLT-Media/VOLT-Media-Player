-- SQLite has had these checks since the first schema. They reject rows that would leave an
-- episode under another show's season, or a file without the title that owns it.
CREATE FUNCTION check_episode_series_consistency() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT series_id FROM seasons WHERE season_id = NEW.season_id)
        IS DISTINCT FROM NEW.series_id THEN
        RAISE EXCEPTION 'episode season_id must belong to series_id';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_episodes_series_consistency
    BEFORE INSERT OR UPDATE OF series_id, season_id ON episodes
    FOR EACH ROW EXECUTE FUNCTION check_episode_series_consistency();

CREATE FUNCTION check_media_source_owner() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.owner_kind IS NULL) <> (NEW.owner_id IS NULL) THEN
        RAISE EXCEPTION 'media source owner_kind and owner_id must both be null or both be set';
    END IF;
    IF NEW.owner_kind NOT IN ('movie', 'episode') THEN
        RAISE EXCEPTION 'media source owner_kind must be movie or episode';
    END IF;
    IF NEW.owner_kind = 'movie'
        AND NOT EXISTS (SELECT 1 FROM movies WHERE movie_id = NEW.owner_id) THEN
        RAISE EXCEPTION 'media source owner movie does not exist';
    END IF;
    IF NEW.owner_kind = 'episode'
        AND NOT EXISTS (SELECT 1 FROM episodes WHERE episode_id = NEW.owner_id) THEN
        RAISE EXCEPTION 'media source owner episode does not exist';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_media_sources_owner_integrity
    BEFORE INSERT OR UPDATE OF owner_kind, owner_id ON media_sources
    FOR EACH ROW EXECUTE FUNCTION check_media_source_owner();
