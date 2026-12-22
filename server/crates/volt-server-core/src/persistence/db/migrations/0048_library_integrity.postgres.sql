-- SQLite has had these checks since 0001. PostgreSQL needs them as well, so that a
-- file, an episode or a saved position can never point at a title that is not there.
CREATE FUNCTION volt_check_episode_series() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT series_id FROM seasons WHERE season_id = NEW.season_id) IS DISTINCT FROM NEW.series_id THEN
        RAISE EXCEPTION 'episode season_id must belong to series_id';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_episodes_series_consistency
    BEFORE INSERT OR UPDATE OF series_id, season_id ON episodes
    FOR EACH ROW EXECUTE FUNCTION volt_check_episode_series();

CREATE FUNCTION volt_check_media_source_owner() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.owner_kind IS NULL) <> (NEW.owner_id IS NULL) THEN
        RAISE EXCEPTION 'media source owner_kind and owner_id must both be null or both be set';
    END IF;
    IF NEW.owner_kind NOT IN ('movie', 'episode') THEN
        RAISE EXCEPTION 'media source owner_kind must be movie or episode';
    END IF;
    IF NEW.owner_kind = 'movie' AND NOT EXISTS (SELECT 1 FROM movies WHERE movie_id = NEW.owner_id) THEN
        RAISE EXCEPTION 'media source owner movie does not exist';
    END IF;
    IF NEW.owner_kind = 'episode' AND NOT EXISTS (SELECT 1 FROM episodes WHERE episode_id = NEW.owner_id) THEN
        RAISE EXCEPTION 'media source owner episode does not exist';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_media_sources_owner_integrity
    BEFORE INSERT OR UPDATE OF owner_kind, owner_id ON media_sources
    FOR EACH ROW EXECUTE FUNCTION volt_check_media_source_owner();

CREATE FUNCTION volt_check_playback_session_item() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.item_kind NOT IN ('movie', 'episode') THEN
        RAISE EXCEPTION 'playback session item_kind must be movie or episode';
    END IF;
    IF NEW.item_kind = 'movie' AND NOT EXISTS (SELECT 1 FROM movies WHERE movie_id = NEW.item_id) THEN
        RAISE EXCEPTION 'playback session movie does not exist';
    END IF;
    IF NEW.item_kind = 'episode' AND NOT EXISTS (SELECT 1 FROM episodes WHERE episode_id = NEW.item_id) THEN
        RAISE EXCEPTION 'playback session episode does not exist';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_playback_sessions_item_integrity
    BEFORE INSERT OR UPDATE OF item_kind, item_id ON playback_sessions
    FOR EACH ROW EXECUTE FUNCTION volt_check_playback_session_item();

CREATE FUNCTION volt_check_playback_bookmark_item() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.item_kind NOT IN ('movie', 'episode') THEN
        RAISE EXCEPTION 'playback bookmark item_kind must be movie or episode';
    END IF;
    IF NEW.item_kind = 'movie' AND NOT EXISTS (SELECT 1 FROM movies WHERE movie_id = NEW.item_id) THEN
        RAISE EXCEPTION 'playback bookmark movie does not exist';
    END IF;
    IF NEW.item_kind = 'episode' AND NOT EXISTS (SELECT 1 FROM episodes WHERE episode_id = NEW.item_id) THEN
        RAISE EXCEPTION 'playback bookmark episode does not exist';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_playback_bookmarks_item_integrity
    BEFORE INSERT OR UPDATE OF item_kind, item_id ON playback_bookmarks
    FOR EACH ROW EXECUTE FUNCTION volt_check_playback_bookmark_item();
