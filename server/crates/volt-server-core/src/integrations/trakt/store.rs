use std::collections::HashMap;

use anyhow::Result;
use uuid::Uuid;
use volt_model::identity::ids::UserId;
use volt_model::personalization::UserItemDataUpdated;

use super::client::Tokens;
use super::messages::{Job, is_known, trakt_rating};
use super::{TraktAccount, TraktOptions};
use crate::integrations::media::{Playback, Title, load_title, text};
use crate::integrations::runtime::PlaybackChange;
use crate::integrations::{now_ms, reached_the_end, unsigned};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

/// Work that couldn't be delivered for this long is given up.
const KEEP_JOBS_FOR_MS: i64 = 14 * 24 * 60 * 60 * 1_000;

#[derive(Clone)]
pub(super) struct TraktStore {
    datastore: StoreDatastore,
}

/// What a request on somebody's behalf needs. No `Debug`: it holds their tokens.
#[derive(Clone)]
pub(super) struct Credentials {
    pub tokens: Tokens,
    pub failures: i64,
}

pub(super) struct QueuedJob {
    pub id: String,
    pub job: Job,
    pub created_at_ms: i64,
}

/// The local side of one title during a sync.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LocalMark {
    pub played: bool,
    pub last_played_at_ms: Option<i64>,
    /// Set once VOLT and Trakt agree that it was watched.
    pub agreed: bool,
    pub ignore_until_ms: Option<i64>,
}

pub(super) type ItemKey = (String, String);

fn flag(value: bool) -> SqlArg {
    SqlArg::I64(value.into())
}

struct Options {
    scrobble: bool,
    sync_watched: bool,
    remove_unwatched: bool,
    sync_ratings: bool,
}

async fn options_tx(tx: &mut SqlTx<'_>, user_id: &str) -> Result<Option<Options>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT scrobble, sync_watched, remove_unwatched, sync_ratings FROM trakt_accounts WHERE user_id = {}",
        &[text(user_id)],
    )
    .await?
    .map(|row| {
        Ok(Options {
            scrobble: row.i64("scrobble")? != 0,
            sync_watched: row.i64("sync_watched")? != 0,
            remove_unwatched: row.i64("remove_unwatched")? != 0,
            sync_ratings: row.i64("sync_ratings")? != 0,
        })
    })
    .transpose()
}

async fn queue_tx(tx: &mut SqlTx<'_>, user_id: &str, job: &Job) -> Result<()> {
    if matches!(job.kind(), "live" | "stop") {
        // Only the newest state of what is playing matters.
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "DELETE FROM trakt_queue WHERE user_id = {} AND kind = 'live'",
            &[text(user_id)],
        )
        .await?;
    }
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO trakt_queue (job_id, user_id, kind, payload_json, created_at_ms) VALUES ({}, {}, {}, {}, {})",
        &[
            text(Uuid::now_v7()),
            text(user_id),
            text(job.kind()),
            text(serde_json::to_string(job)?),
            SqlArg::I64(now_ms()),
        ],
    )
    .await?;
    Ok(())
}

pub(in crate::integrations) async fn on_playback_tx(
    tx: &mut SqlTx<'_>,
    change: PlaybackChange,
    playback: &Playback,
    at_ms: i64,
) -> Result<bool> {
    let scrobbling = options_tx(tx, &playback.user_id).await?.is_some_and(|options| options.scrobble);
    if !scrobbling || !is_known(&playback.title) {
        return Ok(false);
    }
    let title = playback.title.clone();
    let percent = playback.percent();
    let job = match change {
        PlaybackChange::Started | PlaybackChange::Resumed => {
            Job::Start { title, percent: percent.unwrap_or(0.0) }
        }
        PlaybackChange::Paused => Job::Pause { title, percent: percent.unwrap_or(0.0) },
        // Without a length nobody can say how much of it was watched.
        PlaybackChange::Stopped => Job::Stop { title, percent: percent.unwrap_or(0.0), at_ms },
    };
    queue_tx(tx, &playback.user_id, &job).await?;
    Ok(true)
}

struct ItemState {
    played_at_ms: Option<i64>,
    ignore_until_ms: Option<i64>,
    rating: Option<i64>,
}

/// Compares a changed title with what Trakt already knows, and queues the difference.
pub(in crate::integrations) async fn on_item_tx(
    tx: &mut SqlTx<'_>,
    data: &UserItemDataUpdated,
) -> Result<bool> {
    let user_id = data.user_id.to_string();
    let Some(options) = options_tx(tx, &user_id).await? else {
        return Ok(false);
    };
    let row = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT played_at_ms, ignore_until_ms, rating FROM trakt_items
          WHERE user_id = {} AND item_kind = {} AND item_id = {}",
        &[text(&user_id), text(&data.item_kind), text(&data.item_id)],
    )
    .await?;
    let mut state = ItemState { played_at_ms: None, ignore_until_ms: None, rating: None };
    if let Some(row) = row {
        state.played_at_ms = row.opt_i64("played_at_ms")?;
        state.ignore_until_ms = row.opt_i64("ignore_until_ms")?;
        state.rating = row.opt_i64("rating")?;
    }
    let mut jobs = Vec::new();
    let mut changed = false;
    let changed_at_ms = i64::try_from(data.updated_at_ms)?;

    // A show's own mark only sums up its episodes, which have events of their own.
    if options.sync_watched && data.item_kind != "series" {
        let played_at_ms = data.played.then(|| {
            data.last_played_at_ms.and_then(|at| i64::try_from(at).ok()).unwrap_or(0)
        });
        match (state.played_at_ms, played_at_ms) {
            (before, Some(at)) if before != Some(at) => {
                state.played_at_ms = Some(at);
                changed = true;
                let reported_by_scrobble =
                    options.scrobble && just_finished_tx(tx, &user_id, &data.item_kind, &data.item_id).await?;
                if !reported_by_scrobble {
                    jobs.push(HistoryChange::Add(at));
                }
            }
            (Some(_), None) => {
                state.played_at_ms = None;
                // Trakt still lists the old plays. Don't bring them back.
                state.ignore_until_ms = Some(changed_at_ms);
                changed = true;
                if options.remove_unwatched {
                    jobs.push(HistoryChange::Remove);
                }
            }
            _ => {}
        }
    }
    if options.sync_ratings {
        let rating = trakt_rating(data.personal_rating);
        if rating != state.rating {
            state.rating = rating;
            changed = true;
            jobs.push(HistoryChange::Rate(rating));
        }
    }
    if !changed {
        return Ok(false);
    }
    save_item_tx(tx, &user_id, &data.item_kind, &data.item_id, &state).await?;
    if jobs.is_empty() {
        return Ok(false);
    }
    let Some(title) = load_title(tx, &data.item_kind, &data.item_id).await?.filter(is_known) else {
        return Ok(false);
    };
    for job in jobs {
        let title = title.clone();
        let job = match job {
            HistoryChange::Add(at_ms) => Job::AddHistory { title, at_ms },
            HistoryChange::Remove => Job::RemoveHistory { title },
            HistoryChange::Rate(rating) => Job::Rate { title, rating, at_ms: changed_at_ms },
        };
        queue_tx(tx, &user_id, &job).await?;
    }
    Ok(true)
}

enum HistoryChange {
    Add(i64),
    Remove,
    Rate(Option<i64>),
}

async fn save_item_tx(
    tx: &mut SqlTx<'_>,
    user_id: &str,
    kind: &str,
    id: &str,
    state: &ItemState,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO trakt_items (user_id, item_kind, item_id, played_at_ms, ignore_until_ms, rating)
         VALUES ({}, {}, {}, {}, {}, {})
         ON CONFLICT (user_id, item_kind, item_id) DO UPDATE
            SET played_at_ms = excluded.played_at_ms,
                ignore_until_ms = excluded.ignore_until_ms,
                rating = excluded.rating",
        &[
            text(user_id),
            text(kind),
            text(id),
            SqlArg::OptI64(state.played_at_ms),
            SqlArg::OptI64(state.ignore_until_ms),
            SqlArg::OptI64(state.rating),
        ],
    )
    .await?;
    Ok(())
}

/// Finishing a title marks it watched just before its play ends, and the end of the
/// play is what tells Trakt. Sending the mark as well would count it twice.
async fn just_finished_tx(tx: &mut SqlTx<'_>, user_id: &str, kind: &str, id: &str) -> Result<bool> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "SELECT CAST(p.position_ms AS BIGINT) AS position_ms, CAST(p.runtime_ms AS BIGINT) AS runtime_ms
           FROM integration_playback i
           JOIN playback_sessions p ON p.playback_session_id = i.playback_session_id
          WHERE p.user_id = {} AND p.item_kind = {} AND p.item_id = {} AND p.stopped_at_ms IS NOT NULL",
        &[text(user_id), text(kind), text(id)],
    )
    .await?;
    for row in rows {
        if reached_the_end(unsigned(row.i64("position_ms")?), row.opt_i64("runtime_ms")?.map(unsigned)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_credentials(row: &SqlRow) -> Result<Credentials> {
    Ok(Credentials {
        tokens: Tokens {
            access: row.text("access_token")?,
            refresh: row.text("refresh_token")?,
            expires_at_ms: row.i64("expires_at_ms")?,
        },
        failures: row.i64("failures")?,
    })
}

const CREDENTIAL_COLUMNS: &str = "a.access_token, a.refresh_token, a.expires_at_ms, a.failures";

impl TraktStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(super) fn transaction<T, F>(&self, name: &'static str, body: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, body).await })
    }

    fn execute(&self, sql: &'static str, args: Vec<SqlArg>) -> Result<u64> {
        self.transaction("change_trakt", move |tx| {
            let args = args.clone();
            Box::pin(async move { SqlRuntime::execute(SqlExec::Tx(tx), sql, &args).await })
        })
    }

    pub(super) fn rows(&self, sql: String, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await })
    }

    pub fn account(&self, user_id: UserId) -> Result<Option<TraktAccount>> {
        self.rows(
            "SELECT trakt_username, needs_relink, scrobble, sync_watched, remove_unwatched, sync_ratings,
                    last_error, last_synced_at_ms,
                    (SELECT COUNT(*) FROM trakt_queue q WHERE q.user_id = a.user_id) AS waiting
               FROM trakt_accounts a WHERE user_id = {}"
                .to_string(),
            vec![text(user_id)],
        )?
        .first()
        .map(|row| {
            Ok(TraktAccount {
                username: row.text("trakt_username")?,
                needs_relink: row.i64("needs_relink")? != 0,
                scrobble: row.i64("scrobble")? != 0,
                sync_watched: row.i64("sync_watched")? != 0,
                remove_unwatched: row.i64("remove_unwatched")? != 0,
                sync_ratings: row.i64("sync_ratings")? != 0,
                last_error: row.opt_text("last_error")?,
                last_synced_at_ms: row.opt_i64("last_synced_at_ms")?,
                waiting: row.i64("waiting")?,
            })
        })
        .transpose()
    }

    pub fn account_count(&self) -> Result<i64> {
        self.rows("SELECT COUNT(*) AS total FROM trakt_accounts".to_string(), Vec::new())?
            .first()
            .map_or(Ok(0), |row| row.i64("total"))
    }

    /// Linking again keeps a person's choices and what was already agreed, unless it
    /// is a different Trakt account.
    pub fn save_link(&self, user_id: UserId, username: &str, tokens: &Tokens) -> Result<()> {
        let (username, tokens) = (username.to_string(), tokens.clone());
        self.transaction("link_trakt", move |tx| {
            let (username, tokens) = (username.clone(), tokens.clone());
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "DELETE FROM trakt_accounts WHERE user_id = {} AND trakt_username <> {}",
                    &[text(user_id), text(&username)],
                )
                .await?;
                let options = TraktOptions::default();
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "INSERT INTO trakt_accounts (user_id, trakt_username, access_token, refresh_token,
                            expires_at_ms, scrobble, sync_watched, remove_unwatched, sync_ratings, linked_at_ms)
                     VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                     ON CONFLICT (user_id) DO UPDATE
                        SET access_token = excluded.access_token, refresh_token = excluded.refresh_token,
                            expires_at_ms = excluded.expires_at_ms, needs_relink = 0, failures = 0,
                            retry_at_ms = 0, last_error = NULL, next_sync_at_ms = 0, activity_marker = NULL",
                    &[
                        text(user_id),
                        text(&username),
                        text(&tokens.access),
                        text(&tokens.refresh),
                        SqlArg::I64(tokens.expires_at_ms),
                        flag(options.scrobble),
                        flag(options.sync_watched),
                        flag(options.remove_unwatched),
                        flag(options.sync_ratings),
                        SqlArg::I64(now_ms()),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn set_options(&self, user_id: UserId, options: TraktOptions) -> Result<bool> {
        self.transaction("save_trakt_options", move |tx| {
            Box::pin(async move {
                let user = user_id.to_string();
                let Some(before) = options_tx(tx, &user).await? else {
                    return Ok(false);
                };
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE trakt_accounts SET scrobble = {}, sync_watched = {}, remove_unwatched = {},
                            sync_ratings = {} WHERE user_id = {}",
                    &[
                        flag(options.scrobble),
                        flag(options.sync_watched),
                        flag(options.remove_unwatched && options.sync_watched),
                        flag(options.sync_ratings),
                        text(&user),
                    ],
                )
                .await?;
                if before.sync_watched != options.sync_watched {
                    // While it is off both sides change on their own, so what they had
                    // agreed on is worth nothing and turning it on compares afresh.
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE trakt_items SET played_at_ms = NULL, ignore_until_ms = NULL WHERE user_id = {}",
                        &[text(&user)],
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE trakt_accounts SET next_sync_at_ms = 0, activity_marker = NULL WHERE user_id = {}",
                        &[text(&user)],
                    )
                    .await?;
                }
                for (off, kind) in [(!options.scrobble, "live"), (!options.scrobble, "stop"),
                    (!options.sync_watched, "history"), (!options.sync_ratings, "rating")] {
                    if off {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "DELETE FROM trakt_queue WHERE user_id = {} AND kind = {}",
                            &[text(&user), text(kind)],
                        )
                        .await?;
                    }
                }
                Ok(true)
            })
        })
    }

    pub fn unlink(&self, user_id: UserId) -> Result<()> {
        self.execute("DELETE FROM trakt_accounts WHERE user_id = {}", vec![text(user_id)])?;
        Ok(())
    }

    pub fn credentials(&self, user_id: UserId) -> Result<Option<Credentials>> {
        self.rows(
            format!("SELECT {CREDENTIAL_COLUMNS} FROM trakt_accounts a WHERE a.user_id = {{}} AND a.needs_relink = 0"),
            vec![text(user_id)],
        )?
        .first()
        .map(read_credentials)
        .transpose()
    }

    pub fn save_tokens(&self, user_id: UserId, tokens: &Tokens) -> Result<()> {
        self.execute(
            "UPDATE trakt_accounts SET access_token = {}, refresh_token = {}, expires_at_ms = {} WHERE user_id = {}",
            vec![
                text(&tokens.access),
                text(&tokens.refresh),
                SqlArg::I64(tokens.expires_at_ms),
                text(user_id),
            ],
        )?;
        Ok(())
    }

    pub fn require_relink(&self, user_id: UserId) -> Result<()> {
        self.execute("UPDATE trakt_accounts SET needs_relink = 1 WHERE user_id = {}", vec![text(user_id)])?;
        Ok(())
    }

    /// Sign-ins belong to the app that made them, so a new Client ID ends them all.
    pub fn require_relink_for_everyone(&self) -> Result<()> {
        self.execute("UPDATE trakt_accounts SET needs_relink = 1", Vec::new())?;
        Ok(())
    }

    pub fn record_success(&self, user_id: UserId) -> Result<()> {
        self.execute(
            "UPDATE trakt_accounts SET failures = 0, retry_at_ms = 0, last_error = NULL
              WHERE user_id = {} AND (failures <> 0 OR last_error IS NOT NULL)",
            vec![text(user_id)],
        )?;
        Ok(())
    }

    pub fn record_failure(&self, user_id: UserId, retry_at_ms: i64, message: &str) -> Result<()> {
        self.execute(
            "UPDATE trakt_accounts SET failures = failures + 1, retry_at_ms = {}, last_error = {} WHERE user_id = {}",
            vec![SqlArg::I64(retry_at_ms), text(message), text(user_id)],
        )?;
        Ok(())
    }

    /// People with work waiting whose account isn't being left alone for a while.
    pub fn people_with_jobs(&self) -> Result<Vec<UserId>> {
        self.rows(
            "SELECT a.user_id FROM trakt_accounts a
              WHERE a.needs_relink = 0 AND a.retry_at_ms <= {}
                AND EXISTS (SELECT 1 FROM trakt_queue q WHERE q.user_id = a.user_id)"
                .to_string(),
            vec![SqlArg::I64(now_ms())],
        )?
        .iter()
        .map(|row| Ok(row.text("user_id")?.parse()?))
        .collect()
    }

    pub fn next_job(&self, user_id: UserId) -> Result<Option<QueuedJob>> {
        let rows = self.rows(
            "SELECT job_id, payload_json, created_at_ms FROM trakt_queue
              WHERE user_id = {} ORDER BY created_at_ms, job_id LIMIT 1"
                .to_string(),
            vec![text(user_id)],
        )?;
        rows.first()
            .map(|row| {
                Ok(QueuedJob {
                    id: row.text("job_id")?,
                    job: serde_json::from_str(&row.text("payload_json")?)?,
                    created_at_ms: row.i64("created_at_ms")?,
                })
            })
            .transpose()
    }

    pub fn finish_job(&self, job_id: &str) -> Result<()> {
        self.execute("DELETE FROM trakt_queue WHERE job_id = {}", vec![text(job_id)])?;
        Ok(())
    }

    pub fn drop_old_jobs(&self) -> Result<()> {
        self.execute(
            "DELETE FROM trakt_queue WHERE created_at_ms < {}",
            vec![SqlArg::I64(now_ms() - KEEP_JOBS_FOR_MS)],
        )?;
        Ok(())
    }

    pub fn people_to_sync(&self) -> Result<Vec<UserId>> {
        self.rows(
            "SELECT user_id FROM trakt_accounts
              WHERE needs_relink = 0 AND sync_watched = 1 AND next_sync_at_ms <= {} AND retry_at_ms <= {}"
                .to_string(),
            vec![SqlArg::I64(now_ms()), SqlArg::I64(now_ms())],
        )?
        .iter()
        .map(|row| Ok(row.text("user_id")?.parse()?))
        .collect()
    }

    pub fn sync_soon(&self, user_id: UserId) -> Result<bool> {
        Ok(self.execute(
            "UPDATE trakt_accounts SET next_sync_at_ms = 0, retry_at_ms = 0, activity_marker = NULL
              WHERE user_id = {} AND needs_relink = 0",
            vec![text(user_id)],
        )? == 1)
    }

    pub fn activity_marker(&self, user_id: UserId) -> Result<Option<String>> {
        self.rows(
            "SELECT activity_marker FROM trakt_accounts WHERE user_id = {}".to_string(),
            vec![text(user_id)],
        )?
        .first()
        .map_or(Ok(None), |row| row.opt_text("activity_marker"))
    }

    pub fn finish_sync(&self, user_id: UserId, next_at_ms: i64, marker: &str) -> Result<()> {
        self.execute(
            "UPDATE trakt_accounts SET next_sync_at_ms = {}, last_synced_at_ms = {}, activity_marker = {}
              WHERE user_id = {}",
            vec![SqlArg::I64(next_at_ms), SqlArg::I64(now_ms()), text(marker), text(user_id)],
        )?;
        Ok(())
    }

    /// Every film and episode this person has touched, here or through Trakt.
    pub fn local_marks(&self, user_id: UserId) -> Result<HashMap<ItemKey, LocalMark>> {
        let mut marks = HashMap::<ItemKey, LocalMark>::new();
        for row in self.rows(
            "SELECT item_kind, item_id, CAST(last_played_at_ms AS BIGINT) AS last_played_at_ms
               FROM user_item_data
              WHERE user_id = {} AND played = {} AND item_kind IN ('movie', 'episode')"
                .to_string(),
            vec![text(user_id), SqlArg::Bool(true)],
        )? {
            let mark = marks.entry((row.text("item_kind")?, row.text("item_id")?)).or_default();
            mark.played = true;
            mark.last_played_at_ms = row.opt_i64("last_played_at_ms")?;
        }
        for row in self.rows(
            "SELECT item_kind, item_id, played_at_ms, ignore_until_ms FROM trakt_items WHERE user_id = {}".to_string(),
            vec![text(user_id)],
        )? {
            let mark = marks.entry((row.text("item_kind")?, row.text("item_id")?)).or_default();
            mark.agreed = row.opt_i64("played_at_ms")?.is_some();
            mark.ignore_until_ms = row.opt_i64("ignore_until_ms")?;
        }
        Ok(marks)
    }

    /// Notes that both sides know these titles were watched.
    pub fn agree(&self, user_id: UserId, items: Vec<(ItemKey, i64)>) -> Result<()> {
        self.transaction("agree_with_trakt", move |tx| {
            let items = items.clone();
            Box::pin(async move {
                for ((kind, id), at_ms) in &items {
                    agree_tx(tx, user_id, kind, id, *at_ms).await?;
                }
                Ok(())
            })
        })
    }

    pub fn titles(&self, keys: Vec<ItemKey>) -> Result<Vec<Title>> {
        self.transaction("load_trakt_titles", move |tx| {
            let keys = keys.clone();
            Box::pin(async move {
                let mut titles = Vec::with_capacity(keys.len());
                for (kind, id) in &keys {
                    titles.extend(load_title(tx, kind, id).await?);
                }
                Ok(titles)
            })
        })
    }
}

/// Guarded, because the account may have been unlinked while a sync was running.
pub(super) async fn agree_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    kind: &str,
    id: &str,
    at_ms: i64,
) -> Result<bool> {
    Ok(SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO trakt_items (user_id, item_kind, item_id, played_at_ms)
         SELECT user_id, {}, {}, {} FROM trakt_accounts WHERE user_id = {} AND sync_watched = 1
         ON CONFLICT (user_id, item_kind, item_id) DO UPDATE SET played_at_ms = excluded.played_at_ms",
        &[text(kind), text(id), SqlArg::I64(at_ms), text(user_id)],
    )
    .await?
        == 1)
}
