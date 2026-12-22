//! Looks up what an event is about: which title, whose playback, on which device.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{reached_the_end, unsigned};
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};

/// Ids by database, such as `tmdb` or `imdb`.
pub(super) type Ids = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Series {
    pub id: String,
    pub title: String,
    pub year: Option<i64>,
    pub ids: Ids,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Title {
    /// `movie`, `series` or `episode`.
    pub kind: String,
    pub id: String,
    pub title: String,
    pub year: Option<i64>,
    pub ids: Ids,
    pub series: Option<Series>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

impl Title {
    /// "Heat (1995)" or "Severance, season 2 episode 3".
    pub fn label(&self) -> String {
        match (&self.series, self.season, self.episode) {
            (Some(series), Some(season), Some(episode)) => {
                format!("{}, season {season} episode {episode}", series.title)
            }
            _ => match self.year {
                Some(year) => format!("{} ({year})", self.title),
                None => self.title.clone(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Playback {
    pub session_id: String,
    pub user_id: String,
    pub user_name: String,
    pub device_name: String,
    pub device_platform: String,
    pub title: Title,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
}

impl Playback {
    pub fn finished(&self) -> bool {
        reached_the_end(self.position_ms, self.runtime_ms)
    }

    pub fn percent(&self) -> Option<f64> {
        let runtime = self.runtime_ms.filter(|runtime| *runtime > 0)?;
        let percent = self.position_ms as f64 / runtime as f64 * 100.0;
        Some((percent.clamp(0.0, 100.0) * 100.0).round() / 100.0)
    }
}

pub(super) fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

async fn external_ids(tx: &mut SqlTx<'_>, kind: &str, id: &str) -> Result<Ids> {
    SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "SELECT namespace, value FROM metadata_external_refs
          WHERE owner_kind = {} AND owner_id = {} AND namespace IN ('tmdb', 'imdb', 'tvdb')",
        &[text(kind), text(id)],
    )
    .await?
    .iter()
    .map(|row| Ok((row.text("namespace")?, row.text("value")?)))
    .collect()
}

/// `None` when the title is no longer in the library.
pub(super) async fn load_title(tx: &mut SqlTx<'_>, kind: &str, id: &str) -> Result<Option<Title>> {
    let sql = match kind {
        "movie" => "SELECT title, CAST(release_year AS BIGINT) AS year FROM movies WHERE movie_id = {}",
        "series" => "SELECT title, CAST(year AS BIGINT) AS year FROM series WHERE series_id = {}",
        "episode" => {
            "SELECT e.title, CAST(NULL AS BIGINT) AS year, s.series_id, s.title AS series_title,
                    CAST(s.year AS BIGINT) AS series_year,
                    CAST(n.season_number AS BIGINT) AS season,
                    CAST(e.episode_number AS BIGINT) AS episode
               FROM episodes e
               JOIN seasons n ON n.season_id = e.season_id
               JOIN series s ON s.series_id = e.series_id
              WHERE e.episode_id = {}"
        }
        _ => return Ok(None),
    };
    let Some(row) = SqlRuntime::fetch_optional(SqlExec::Tx(tx), sql, &[text(id)]).await? else {
        return Ok(None);
    };
    let mut title = Title {
        kind: kind.to_string(),
        id: id.to_string(),
        title: row.text("title")?,
        year: row.opt_i64("year")?,
        ids: external_ids(tx, kind, id).await?,
        series: None,
        season: None,
        episode: None,
    };
    if kind == "episode" {
        let series_id = row.text("series_id")?;
        title.season = row.opt_i64("season")?;
        title.episode = row.opt_i64("episode")?;
        title.series = Some(Series {
            ids: external_ids(tx, "series", &series_id).await?,
            id: series_id,
            title: row.text("series_title")?,
            year: row.opt_i64("series_year")?,
        });
    }
    Ok(Some(title))
}

/// `None` when the session or its title is gone.
pub(super) async fn load_playback(tx: &mut SqlTx<'_>, session_id: &str) -> Result<Option<Playback>> {
    let Some(row) = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT p.user_id, u.display_name, COALESCE(d.custom_name, d.name) AS device_name, d.platform,
                p.item_kind, p.item_id,
                CAST(p.position_ms AS BIGINT) AS position_ms,
                CAST(p.runtime_ms AS BIGINT) AS runtime_ms
           FROM playback_sessions p
           JOIN users u ON u.user_id = p.user_id
           JOIN devices d ON d.device_id = p.device_id
          WHERE p.playback_session_id = {}",
        &[text(session_id)],
    )
    .await?
    else {
        return Ok(None);
    };
    let (kind, item_id) = (row.text("item_kind")?, row.text("item_id")?);
    let Some(title) = load_title(tx, &kind, &item_id).await? else {
        return Ok(None);
    };
    Ok(Some(Playback {
        session_id: session_id.to_string(),
        user_id: row.text("user_id")?,
        user_name: row.text("display_name")?,
        device_name: row.text("device_name")?,
        device_platform: row.text("platform")?,
        title,
        position_ms: unsigned(row.i64("position_ms")?),
        runtime_ms: row.opt_i64("runtime_ms")?.map(unsigned),
    }))
}
