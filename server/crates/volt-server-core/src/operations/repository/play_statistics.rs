use std::collections::{BTreeSet, HashMap};

use super::*;
use crate::operations::model::{PlayStatistics, PlayStatisticsDay, PlayStatisticsEntry};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_ENTRIES: usize = 10;

#[derive(Default)]
struct Tally {
    label: String,
    plays: u64,
    watched_ms: u64,
    users: BTreeSet<String>,
}

fn add(tallies: &mut HashMap<String, Tally>, key: String, label: &str, user: &str, watched_ms: u64) {
    let tally = tallies.entry(key).or_default();
    if tally.label.is_empty() {
        tally.label = label.to_string();
    }
    tally.plays += 1;
    tally.watched_ms += watched_ms;
    tally.users.insert(user.to_string());
}

fn ranked(tallies: HashMap<String, Tally>) -> Vec<PlayStatisticsEntry> {
    let mut entries: Vec<_> = tallies
        .into_iter()
        .map(|(key, tally)| PlayStatisticsEntry {
            key,
            label: tally.label,
            plays: tally.plays,
            watched_ms: tally.watched_ms,
            viewers: tally.users.len() as u64,
        })
        .collect();
    entries.sort_by(|left, right| {
        right
            .plays
            .cmp(&left.plays)
            .then(right.watched_ms.cmp(&left.watched_ms))
            .then(left.label.cmp(&right.label))
            .then(left.key.cmp(&right.key))
    });
    entries.truncate(MAX_ENTRIES);
    entries
}

impl MetricsRepository {
    /// Plays that got past the first frame over the last `days` local days, today
    /// included. Episodes count towards their series.
    pub fn play_statistics(&self, days: u32, utc_offset_minutes: i32) -> Result<PlayStatistics> {
        if !(1..=366).contains(&days) {
            bail!("statistics cover between 1 and 366 days");
        }
        if !(-14 * 60..=14 * 60).contains(&utc_offset_minutes) {
            bail!("invalid time zone offset");
        }
        let offset_ms = i64::from(utc_offset_minutes) * 60_000;
        let now = TimestampMs::now().0 as i64;
        let today = (now + offset_ms).div_euclid(DAY_MS) * DAY_MS - offset_ms;
        let start = today - i64::from(days - 1) * DAY_MS;

        let datastore = self.datastore.clone();
        let watched = match &datastore {
            StoreDatastore::Sqlite { .. } => "json_extract(w.data_json, '$.watchedMs')",
            StoreDatastore::Postgres { .. } => "CAST(w.data_json AS jsonb)->>'watchedMs'",
        };
        let sql = format!(
            r#"
            SELECT p.user_id, u.display_name, p.item_kind, p.started_at_ms, p.mode, d.platform,
                CASE WHEN p.item_kind = 'movie' THEN p.item_id ELSE COALESCE(e.series_id, p.item_id) END AS title_id,
                COALESCE(m.title, s.title, 'Removed title') AS title,
                CAST({watched} AS BIGINT) AS watched_ms
            FROM playback_sessions p
            JOIN users u ON u.user_id = p.user_id
            JOIN devices d ON d.device_id = p.device_id
            LEFT JOIN movies m ON p.item_kind = 'movie' AND m.movie_id = p.item_id
            LEFT JOIN episodes e ON p.item_kind = 'episode' AND e.episode_id = p.item_id
            LEFT JOIN series s ON s.series_id = e.series_id
            LEFT JOIN recommendation_watch w
                ON w.user_id = p.user_id AND w.session_id = p.playback_session_id
            WHERE p.started_at_ms >= {{}} AND p.position_ms > 0
        "#
        );
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &[SqlArg::I64(start)]).await?;
            let mut statistics = PlayStatistics {
                days: (0..i64::from(days))
                    .map(|day| PlayStatisticsDay {
                        start_ms: start + day * DAY_MS,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let mut titles = HashMap::new();
            let mut users = HashMap::new();
            let mut platforms = HashMap::new();
            let mut methods = HashMap::new();
            for row in &rows {
                let user = row.text("user_id")?;
                let watched = row.opt_i64("watched_ms")?.unwrap_or(0).max(0) as u64;
                statistics.total_plays += 1;
                statistics.total_watched_ms += watched;
                let day = (row.i64("started_at_ms")? - start).div_euclid(DAY_MS);
                // A device clock ahead of the server can never push past today.
                let day = usize::try_from(day)?.min(statistics.days.len() - 1);
                statistics.days[day].plays += 1;
                statistics.days[day].watched_ms += watched;
                let title_key = format!("{}:{}", row.text("item_kind")?, row.text("title_id")?);
                add(&mut titles, title_key, &row.text("title")?, &user, watched);
                add(&mut users, user.clone(), &row.text("display_name")?, &user, watched);
                let platform = row.text("platform")?;
                add(&mut platforms, platform.clone(), &platform, &user, watched);
                let method = row.text("mode")?;
                add(&mut methods, method.clone(), &method, &user, watched);
            }
            statistics.titles = ranked(titles);
            statistics.users = ranked(users);
            statistics.platforms = ranked(platforms);
            statistics.methods = ranked(methods);
            Ok(statistics)
        })
    }
}
