//! Finds titles that have just joined a library.
//!
//! A title counts as added when one of its files is matched for the first time. The
//! files are remembered, not the titles, so correcting a match, replacing a file with a
//! better one or adding a second version announces nothing.

use std::time::Duration;

use anyhow::{Context, Result};
use uuid::Uuid;
use volt_model::events::envelope::EventEnvelope;
use volt_model::server_events::{
    AddedTitle, AddedTitleKind, LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded,
    MAX_TITLES_PER_EVENT,
};

use super::ServerEventsService;
use crate::persistence::event_store::insert_event_log_row_tx;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore,
};

/// How long a library has to be quiet before its new titles are announced together.
#[derive(Debug, Clone, Copy)]
pub(super) struct Settling {
    pub quiet: Duration,
    /// New titles wait no longer than this, even while more files arrive.
    pub longest_wait: Duration,
    /// A first import ends when nothing has been added for this long, even if some
    /// files could not be read or matched.
    pub first_import_idle: Duration,
}

impl Default for Settling {
    fn default() -> Self {
        Self {
            quiet: Duration::from_secs(60),
            longest_wait: Duration::from_secs(30 * 60),
            first_import_idle: Duration::from_secs(60 * 60),
        }
    }
}

struct LibraryActivity {
    first_import: bool,
    has_files: bool,
    scanned: bool,
    scanning: bool,
    waiting_files: bool,
    oldest_new_ms: Option<i64>,
    last_added_ms: i64,
}

impl LibraryActivity {
    fn is_ready(&self, settling: Settling, now_ms: i64) -> bool {
        let older = |at: i64, age: Duration| at.saturating_add(age.as_millis() as i64) <= now_ms;
        let quiet =
            !self.scanning && !self.waiting_files && older(self.last_added_ms, settling.quiet);
        if self.first_import {
            // An empty library is finished once it has been looked at.
            return (self.has_files || self.scanned)
                && (quiet || older(self.last_added_ms, settling.first_import_idle));
        }
        self.oldest_new_ms
            .is_some_and(|oldest| quiet || older(oldest, settling.longest_wait))
    }
}

impl ServerEventsService {
    pub(super) fn announce_new_titles(&self, settling: Settling, now_ms: u64) -> Result<()> {
        let now_ms = i64::try_from(now_ms).context("the clock is out of range")?;
        let datastore = self.datastore.clone();
        let libraries = wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT library_root_id FROM library_roots WHERE enabled = {} ORDER BY library_root_id",
                &[SqlArg::Bool(true)],
            )
            .await?
            .iter()
            .map(|row| row.text("library_root_id"))
            .collect::<Result<Vec<_>>>()
        })?;
        for library in libraries {
            let datastore = self.datastore.clone();
            let id = library.clone();
            let activity = wait_for_sql(async move { library_activity(&datastore, &id).await })?;
            if !activity.is_ready(settling, now_ms) {
                continue;
            }
            let datastore = self.datastore.clone();
            let first_import = activity.first_import;
            let event = wait_for_sql(async move {
                SqlRuntime::run_in_transaction(&datastore, "announce_new_titles", move |tx| {
                    let library = library.clone();
                    Box::pin(async move { announce(tx, library, first_import, now_ms).await })
                })
                .await
            })?;
            if let Some(event) = event {
                self.event_bus.publish_committed(event)?;
            }
        }
        Ok(())
    }
}

async fn library_activity(datastore: &StoreDatastore, library: &str) -> Result<LibraryActivity> {
    let library_arg = || SqlArg::Text(library.to_string());
    let row = SqlRuntime::fetch_optional(
        datastore.read_exec(),
        "SELECT
            (SELECT COUNT(*) FROM library_first_imports WHERE library_root_id = {}) AS imported,
            (SELECT COUNT(*) FROM media_sources WHERE library_root_id = {}) AS files,
            (SELECT CASE WHEN EXISTS (SELECT 1 FROM job_runs WHERE job_id = {} AND state = 'succeeded')
                    THEN 1 ELSE 0 END) AS scans,
            (SELECT COUNT(*) FROM job_runs
              WHERE job_id = {} AND state IN ('queued', 'running', 'cancel_requested')) AS active_scans,
            (SELECT COUNT(*) FROM media_sources s
               LEFT JOIN ingest_candidates c ON c.media_source_id = s.media_source_id
              WHERE s.library_root_id = {} AND s.availability_status = 'available'
                AND (s.probe_status = 'pending'
                     OR (s.probe_status = 'ready' AND c.metadata_status = 'pending'
                         AND c.ingest_status <> 'unavailable'))) AS waiting,
            (SELECT MIN(s.created_at_ms) FROM media_sources s
               LEFT JOIN title_announcements a ON a.media_source_id = s.media_source_id
              WHERE s.library_root_id = {} AND s.availability_status = 'available'
                AND s.owner_id IS NOT NULL AND a.media_source_id IS NULL) AS oldest_new,
            (SELECT MAX(created_at_ms) FROM media_sources WHERE library_root_id = {}) AS last_file,
            (SELECT MAX(created_at_ms) FROM movies WHERE library_root_id = {}) AS last_movie,
            (SELECT MAX(e.created_at_ms) FROM episodes e
               JOIN series r ON r.series_id = e.series_id
              WHERE r.library_root_id = {}) AS last_episode",
        &[
            library_arg(),
            library_arg(),
            SqlArg::Text(format!("library.scan_root.{library}")),
            SqlArg::Text(format!("library.scan_root.{library}")),
            library_arg(),
            library_arg(),
            library_arg(),
            library_arg(),
            library_arg(),
        ],
    )
    .await?
    .context("the library activity query returned nothing")?;
    Ok(LibraryActivity {
        first_import: row.i64("imported")? == 0,
        has_files: row.i64("files")? > 0,
        scanned: row.i64("scans")? > 0,
        scanning: row.i64("active_scans")? > 0,
        waiting_files: row.i64("waiting")? > 0,
        oldest_new_ms: row.opt_i64("oldest_new")?,
        last_added_ms: ["last_file", "last_movie", "last_episode"]
            .into_iter()
            .map(|column| row.opt_i64(column))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .max()
            .unwrap_or_default(),
    })
}

async fn announce(
    tx: &mut SqlTx<'_>,
    library: String,
    first_import: bool,
    now_ms: i64,
) -> Result<Option<EventEnvelope>> {
    let batch_id = Uuid::now_v7().to_string();
    tx.execute(
        "INSERT INTO title_announcements
            (media_source_id, library_root_id, item_kind, item_id, batch_id, announced_at_ms)
         SELECT s.media_source_id, s.library_root_id, s.owner_kind, s.owner_id,
                CASE WHEN EXISTS (
                         SELECT 1 FROM title_announcements known
                          WHERE known.item_kind = s.owner_kind AND known.item_id = s.owner_id)
                       OR EXISTS (
                         SELECT 1 FROM media_sources other
                           JOIN title_announcements known ON known.media_source_id = other.media_source_id
                          WHERE other.owner_kind = s.owner_kind AND other.owner_id = s.owner_id)
                     THEN NULL ELSE {} END,
                {}
           FROM media_sources s
          WHERE s.library_root_id = {} AND s.availability_status = 'available'
            AND s.owner_id IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM title_announcements done
                             WHERE done.media_source_id = s.media_source_id)",
        &[
            SqlArg::Text(batch_id.clone()),
            SqlArg::I64(now_ms),
            SqlArg::Text(library.clone()),
        ],
    )
    .await?;
    if first_import {
        tx.execute(
            "INSERT INTO library_first_imports (library_root_id, completed_at_ms) VALUES ({}, {})
             ON CONFLICT (library_root_id) DO NOTHING",
            &[SqlArg::Text(library.clone()), SqlArg::I64(now_ms)],
        )
        .await?;
    }
    let total = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT COUNT(*) AS total FROM (
            SELECT DISTINCT item_kind, item_id FROM title_announcements WHERE batch_id = {}
         ) AS titles",
        &[SqlArg::Text(batch_id.clone())],
    )
    .await?
    .context("the new title count returned nothing")?
    .i64("total")?;
    if total == 0 {
        return Ok(None);
    }
    let items = load_batch(SqlExec::Tx(tx), &batch_id, MAX_TITLES_PER_EVENT).await?;
    let payload = LibraryTitlesAdded {
        library_root_id: library,
        first_import,
        total_count: u64::try_from(total)?,
        batch_id,
        items,
    };
    insert_event_log_row_tx(
        tx,
        LIBRARY_TITLES_ADDED_TOPIC.to_string(),
        None,
        serde_json::to_value(payload)?,
    )
    .await
    .map(Some)
}

/// The titles of one announced batch, in the order people would list them.
pub(crate) async fn load_batch(
    exec: SqlExec<'_, '_>,
    batch_id: &str,
    limit: usize,
) -> Result<Vec<AddedTitle>> {
    SqlRuntime::fetch_all(
        exec,
        "SELECT a.item_kind, a.item_id, m.title AS movie_title, m.release_year,
                e.title AS episode_title, e.episode_number, n.season_number,
                r.series_id, r.title AS series_title, r.year AS series_year
           FROM (SELECT DISTINCT item_kind, item_id FROM title_announcements WHERE batch_id = {}) a
           LEFT JOIN movies m ON a.item_kind = 'movie' AND m.movie_id = a.item_id
           LEFT JOIN episodes e ON a.item_kind = 'episode' AND e.episode_id = a.item_id
           LEFT JOIN seasons n ON n.season_id = e.season_id
           LEFT JOIN series r ON r.series_id = e.series_id
          WHERE m.movie_id IS NOT NULL OR r.series_id IS NOT NULL
          ORDER BY CASE WHEN a.item_kind = 'movie' THEN 0 ELSE 1 END,
                   LOWER(COALESCE(m.title, r.title)), a.item_kind, r.series_id,
                   n.season_number, e.episode_number, a.item_id
          LIMIT {}",
        &[
            SqlArg::Text(batch_id.to_string()),
            SqlArg::I64(i64::try_from(limit)?),
        ],
    )
    .await?
    .iter()
    .map(added_title)
    .collect()
}

fn added_title(row: &SqlRow) -> Result<AddedTitle> {
    let item_id = row.text("item_id")?;
    let year = |column| -> Result<Option<i32>> {
        Ok(row
            .opt_i64(column)?
            .and_then(|year| i32::try_from(year).ok()))
    };
    Ok(if row.text("item_kind")? == "movie" {
        AddedTitle {
            item_kind: AddedTitleKind::Movie,
            item_id,
            title: row.text("movie_title")?,
            year: year("release_year")?,
            series_id: None,
            series_title: None,
            season_number: None,
            episode_number: None,
        }
    } else {
        AddedTitle {
            item_kind: AddedTitleKind::Episode,
            item_id,
            title: row.text("episode_title")?,
            year: year("series_year")?,
            series_id: row.opt_text("series_id")?,
            series_title: row.opt_text("series_title")?,
            season_number: row.opt_i32("season_number")?,
            episode_number: row.opt_i32("episode_number")?,
        }
    })
}
