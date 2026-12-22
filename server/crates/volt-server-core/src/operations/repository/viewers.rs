use super::*;
use crate::operations::model::{ViewerHistoryPage, ViewerOverview, ViewingSession};

// Use the same indexed anime classification as discovery, plus explicit anime roots.
// A genre of animation alone is not evidence that a title is anime.
fn anime_sql(datastore: &StoreDatastore) -> &'static str {
    match datastore {
        StoreDatastore::Sqlite { .. } => "COALESCE(json_extract(t.data_json, '$.isAnime'), 0) = 1",
        StoreDatastore::Postgres { .. } => {
            "COALESCE(CAST(t.data_json AS jsonb)->>'isAnime', 'false') = 'true'"
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct HistoryCursor {
    started_at_ms: u64,
    id: String,
}

impl MetricsRepository {
    pub fn viewer_overview(&self) -> Result<Vec<ViewerOverview>> {
        let datastore = self.datastore.clone();
        let anime = anime_sql(&datastore);
        let watch_time = match &datastore {
            StoreDatastore::Sqlite { .. } => "json_extract(data_json, '$.watchedMs')",
            StoreDatastore::Postgres { .. } => "CAST(data_json AS jsonb)->>'watchedMs'",
        };
        let sql = format!(
            r#"
            WITH classified AS (
                SELECT p.*, CASE WHEN r.collection_type = 'anime' OR {anime} THEN 'anime'
                    WHEN p.item_kind = 'movie' THEN 'movie' ELSE 'tv' END AS category
                FROM playback_sessions p
                LEFT JOIN library_roots r ON r.library_root_id = p.library_root_id
                LEFT JOIN episodes e ON p.item_kind = 'episode' AND e.episode_id = p.item_id
                LEFT JOIN recommendation_titles t ON t.item_ref =
                    CASE WHEN p.item_kind = 'movie' THEN 'movie:' || p.item_id ELSE 'series:' || e.series_id END
            ), played AS (
                SELECT user_id, category, item_kind, item_id FROM classified
                WHERE position_ms > 0 GROUP BY user_id, category, item_kind, item_id
            ), counts AS (
                SELECT user_id,
                    SUM(CASE WHEN category = 'movie' THEN 1 ELSE 0 END) AS movies,
                    SUM(CASE WHEN category = 'tv' THEN 1 ELSE 0 END) AS tv,
                    SUM(CASE WHEN category = 'anime' THEN 1 ELSE 0 END) AS anime
                FROM played GROUP BY user_id
            ), activity AS (
                SELECT user_id, MAX(seen) AS last_seen FROM (
                    SELECT user_id, last_seen_at_ms AS seen FROM sessions
                    UNION ALL SELECT user_id, updated_at_ms AS seen FROM playback_sessions
                ) seen GROUP BY user_id
            ), plays AS (
                SELECT user_id, COUNT(*) AS plays,
                    SUM(CASE WHEN started_at_ms >= {{}} AND position_ms > 0 THEN 1 ELSE 0 END) AS plays_recent,
                    SUM(CASE WHEN state NOT IN ('ended','stopped','failed','idle')
                        AND stopped_at_ms IS NULL AND last_heartbeat_at_ms > {{}} THEN 1 ELSE 0 END) AS active
                FROM playback_sessions GROUP BY user_id
            ), watch_time AS (
                SELECT user_id, CAST(SUM(CAST({watch_time} AS BIGINT)) AS BIGINT) AS measured_ms
                FROM recommendation_watch GROUP BY user_id
            )
            SELECT u.user_id, u.username, u.display_name, a.last_seen,
                COALESCE(c.movies,0) AS movies, COALESCE(c.tv,0) AS tv, COALESCE(c.anime,0) AS anime,
                COALESCE(p.plays,0) AS plays, COALESCE(p.plays_recent,0) AS plays_recent, w.measured_ms, COALESCE(p.active,0) AS active
            FROM users u LEFT JOIN counts c ON c.user_id = u.user_id
            LEFT JOIN activity a ON a.user_id = u.user_id LEFT JOIN plays p ON p.user_id = u.user_id
            LEFT JOIN watch_time w ON w.user_id = u.user_id
            ORDER BY COALESCE(a.last_seen,0) DESC, u.username, u.user_id
        "#
        );
        let now = TimestampMs::now().0;
        let recent = now.saturating_sub(crate::playback::SILENT_AFTER_MS) as i64;
        let month = now.saturating_sub(30 * 24 * 60 * 60 * 1000) as i64;
        wait_for_sql(async move {
            SqlRuntime::fetch_all(datastore.read_exec(), &sql, &[SqlArg::I64(month), SqlArg::I64(recent)])
                .await?
                .iter()
                .map(|row| {
                    Ok(ViewerOverview {
                        user_id: row.text("user_id")?,
                        username: row.text("username")?,
                        display_name: row.text("display_name")?,
                        last_seen_at_ms: row.opt_i64("last_seen")?.map(|v| v.max(0) as u64),
                        movies: row.i64("movies")?.max(0) as u64,
                        tv: row.i64("tv")?.max(0) as u64,
                        anime: row.i64("anime")?.max(0) as u64,
                        plays_last_30_days: row.i64("plays_recent")?.max(0) as u64,
                        measured_watch_ms: row.opt_i64("measured_ms")?.map(|ms| ms.max(0) as u64),
                        plays: row.i64("plays")?.max(0) as u64,
                        active_streams: row.i64("active")?.max(0) as u64,
                    })
                })
                .collect()
        })
    }

    pub fn viewer_history(
        &self,
        user_id: String,
        cursor: Option<String>,
        limit: u32,
    ) -> Result<ViewerHistoryPage> {
        if !(1..=100).contains(&limit) {
            bail!("history page size must be between 1 and 100");
        }
        let cursor = cursor
            .map(|value| -> Result<HistoryCursor> {
                if value.len() > 256 {
                    bail!("invalid history cursor");
                }
                let parsed: HistoryCursor =
                    serde_json::from_str(&value).context("invalid history cursor")?;
                uuid::Uuid::parse_str(&parsed.id).context("invalid history cursor id")?;
                i64_from_u64(parsed.started_at_ms, "cursor timestamp")?;
                Ok(parsed)
            })
            .transpose()?;
        let mut args = vec![SqlArg::Text(user_id)];
        let filter = if let Some(cursor) = cursor {
            args.extend([
                SqlArg::I64(cursor.started_at_ms as i64),
                SqlArg::I64(cursor.started_at_ms as i64),
                SqlArg::Text(cursor.id),
            ]);
            "AND (p.started_at_ms < {} OR (p.started_at_ms = {} AND p.playback_session_id < {}))"
        } else {
            ""
        };
        args.push(SqlArg::I64(i64::from(limit) + 1));
        let sql = format!(
            r#"
            SELECT p.*, u.display_name, d.name AS device_name, d.platform,
                COALESCE(m.title, s.title || ' · S' || CAST(sn.season_number AS TEXT) || ' E' || CAST(e.episode_number AS TEXT) || ' · ' || e.title, 'Unavailable title') AS title
            FROM playback_sessions p JOIN users u ON u.user_id = p.user_id JOIN devices d ON d.device_id = p.device_id
            LEFT JOIN movies m ON p.item_kind = 'movie' AND m.movie_id = p.item_id
            LEFT JOIN episodes e ON p.item_kind = 'episode' AND e.episode_id = p.item_id
            LEFT JOIN series s ON s.series_id = e.series_id LEFT JOIN seasons sn ON sn.season_id = e.season_id
            WHERE p.user_id = {{}} {filter}
            ORDER BY p.started_at_ms DESC, p.playback_session_id DESC LIMIT {{}}
        "#
        );
        let datastore = self.datastore.clone();
        let now = TimestampMs::now().0;
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await?;
            let mut sessions: Vec<ViewingSession> = rows
                .iter()
                .take(limit as usize)
                .map(|row| {
                    Ok(ViewingSession {
                        id: row.text("playback_session_id")?,
                        user_id: row.text("user_id")?,
                        user_name: row.text("display_name")?,
                        device_name: row.text("device_name")?,
                        platform: row.text("platform")?,
                        title: row.text("title")?,
                        mode: row.text("mode")?,
                        state: row.text("state")?,
                        position_ms: row.i64("position_ms")?.max(0) as u64,
                        runtime_ms: row.opt_i64("runtime_ms")?.map(|v| v.max(0) as u64),
                        started_at_ms: row.i64("started_at_ms")?.max(0) as u64,
                        updated_at_ms: row.i64("updated_at_ms")?.max(0) as u64,
                        active: !matches!(
                            row.text("state")?.as_str(),
                            "ended" | "stopped" | "failed" | "idle"
                        ) && row.opt_i64("stopped_at_ms")?.is_none()
                            && row.i64("last_heartbeat_at_ms")?.max(0) as u64
                                > now.saturating_sub(crate::playback::SILENT_AFTER_MS),
                    })
                })
                .collect::<Result<_>>()?;
            let next_cursor = if rows.len() > limit as usize {
                sessions
                    .last()
                    .map(|last| {
                        serde_json::to_string(&HistoryCursor {
                            started_at_ms: last.started_at_ms,
                            id: last.id.clone(),
                        })
                    })
                    .transpose()?
            } else {
                None
            };
            Ok(ViewerHistoryPage {
                sessions: std::mem::take(&mut sessions),
                next_cursor,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::AppConfig,
        persistence::{assembly::DatastoreAssembly, migrations::MigrationMode},
    };

    #[test]
    fn viewer_totals_cover_all_history_and_pages_are_isolated_and_stable() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = root.path().join("history.sqlite3");
        let assembly = wait_for_sql(DatastoreAssembly::connect(
            config.datastore_config(MigrationMode::Apply)?,
        ))?;
        let repository = MetricsRepository::with_datastore(assembly.datastore());
        let db = repository.datastore.clone();
        let now = TimestampMs::now().0 as i64;
        wait_for_sql(async move {
            for sql in [
                "INSERT INTO library_roots(library_root_id,name,path,created_at_ms,collection_type) VALUES ('root','Movies','/movies',1,'movies'),('anime','Anime','/anime',1,'anime')",
                "INSERT INTO users(user_id,username,display_name,role,created_at_ms,updated_at_ms) VALUES ('one','one','One','user',1,1),('two','two','Two','user',1,1),('never','never','Never','user',1,1)",
                "INSERT INTO devices(device_id,client_device_id,name,platform,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ('device','device','Test browser','web',1,1,1)",
                "INSERT INTO sessions(session_id,user_id,device_id,authentication_method,created_at_ms,last_seen_at_ms) VALUES ('auth','one','device','password',1,99999),('auth2','two','device','password',1,1)",
                "INSERT INTO media_sources(media_source_id,library_root_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ('source','root','/movies/a.mp4','a.mp4','Movie',1,1,'available','ready','[]','[]',1,1,1)",
                "INSERT INTO movies(movie_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES ('film','root','Movie',1,1,1),('indexed-anime','root','Anime film',1,1,1),('root-anime','anime','Anime movie',1,1,1),('unplayed','root','Unplayed',1,1,1)",
                "INSERT INTO series(series_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES ('show','root','Test show',1,1,1)",
                "INSERT INTO seasons(season_id,series_id,season_number,title,created_at_ms,updated_at_ms) VALUES ('season','show',2,'Season 2',1,1)",
                "INSERT INTO episodes(episode_id,series_id,season_id,title,episode_number,metadata_complete,created_at_ms,updated_at_ms) VALUES ('episode','show','season','The episode',3,1,1,1)",
                "INSERT INTO recommendation_titles(item_ref,library_id,kind,source_updated_at_ms,added_at_ms,quality,data_json) VALUES ('movie:indexed-anime','root','movie',1,1,1,'{\"isAnime\":true}')",
            ] {
                SqlRuntime::execute(db.read_exec(), sql, &[]).await?;
            }
            // 230 repeat sessions exceed the former global 200-row cap; ties exercise the cursor id.
            for n in 0..236 {
                let (user, auth, root, kind, item, position, state, heartbeat) = match n {
                    230 => ("one", "auth", "root", "episode", "episode", 500, "ended", 1),
                    231 => (
                        "one",
                        "auth",
                        "anime",
                        "movie",
                        "root-anime",
                        500,
                        "ended",
                        1,
                    ),
                    232 => (
                        "one",
                        "auth",
                        "root",
                        "movie",
                        "indexed-anime",
                        500,
                        "ended",
                        1,
                    ),
                    233 => ("one", "auth", "root", "movie", "unplayed", 0, "failed", 1),
                    234 => ("two", "auth2", "root", "movie", "film", 500, "playing", now),
                    235 => ("one", "auth", "root", "movie", "film", 500, "playing", 1),
                    _ => ("one", "auth", "root", "movie", "film", 500, "ended", 1),
                };
                let sql = "INSERT INTO playback_sessions(playback_session_id,auth_session_id,user_id,device_id,library_root_id,item_kind,item_id,media_source_id,mode,state,position_ms,runtime_ms,started_at_ms,updated_at_ms,last_heartbeat_at_ms) VALUES ({},{},{},'device',{},{},{},'source','hls_transcode',{},{},1000,100,200,{})";
                SqlRuntime::execute(
                    db.read_exec(),
                    sql,
                    &[
                        SqlArg::Text(uuid::Uuid::now_v7().to_string()),
                        SqlArg::Text(auth.into()),
                        SqlArg::Text(user.into()),
                        SqlArg::Text(root.into()),
                        SqlArg::Text(kind.into()),
                        SqlArg::Text(item.into()),
                        SqlArg::Text(state.into()),
                        SqlArg::I64(position),
                        SqlArg::I64(heartbeat),
                    ],
                )
                .await?;
            }
            SqlRuntime::execute(db.read_exec(),
                "UPDATE playback_sessions SET started_at_ms = {} WHERE user_id = 'two'",
                &[SqlArg::I64(now)]).await?;
            SqlRuntime::execute(db.read_exec(),
                r#"INSERT INTO recommendation_watch(user_id,session_id,item_ref,data_json,updated_at_ms) VALUES ('one','watch','movie:film','{"watchedMs":20000}',200)"#,
                &[]).await?;
            Ok::<_, anyhow::Error>(())
        })?;
        let viewers = repository.viewer_overview()?;
        assert_eq!(viewers.len(), 3);
        let one = viewers.iter().find(|v| v.user_id == "one").unwrap();
        assert_eq!(
            (one.movies, one.tv, one.anime, one.plays, one.active_streams),
            (1, 1, 2, 235, 0)
        );
        assert_eq!(one.last_seen_at_ms, Some(99999));
        assert_eq!(one.plays_last_30_days, 0);
        assert_eq!(one.measured_watch_ms, Some(20_000));
        let two = viewers.iter().find(|v| v.user_id == "two").unwrap();
        assert_eq!(two.plays_last_30_days, 1);
        assert_eq!(two.measured_watch_ms, None);
        assert_eq!(
            viewers
                .iter()
                .find(|v| v.user_id == "two")
                .unwrap()
                .active_streams,
            1
        );
        assert_eq!(
            viewers
                .iter()
                .find(|v| v.user_id == "never")
                .unwrap()
                .last_seen_at_ms,
            None
        );
        let mut cursor = None;
        let mut ids = std::collections::BTreeSet::new();
        let mut found_episode = false;
        loop {
            let page = repository.viewer_history("one".into(), cursor, 40)?;
            assert!(page.sessions.len() <= 40);
            for session in page.sessions {
                assert_eq!(session.user_id, "one");
                assert!(ids.insert(session.id));
                found_episode |= session.title == "Test show · S2 E3 · The episode";
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(ids.len(), 235);
        assert!(found_episode);
        assert!(
            repository
                .viewer_history("never".into(), None, 40)?
                .sessions
                .is_empty()
        );
        assert!(repository.viewer_history("one".into(), None, 0).is_err());
        assert!(repository.viewer_history("one".into(), None, 101).is_err());
        assert!(
            repository
                .viewer_history("one".into(), Some("invalid".into()), 40)
                .is_err()
        );
        Ok(())
    }
}
