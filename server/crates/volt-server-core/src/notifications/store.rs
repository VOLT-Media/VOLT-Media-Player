use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use uuid::Uuid;
use volt_model::identity::ids::{LibraryId, SessionId, UserId};
use volt_model::server_events::AddedTitle;

use super::model::{
    DeviceOwner, EpisodeAlerts, Notification, NotificationKind, NotificationPreferences,
};
use super::wording::{self, TitleLine};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::server_events::load_batch;

const CURSOR_KEY: &str = "event_cursor";
/// Unread notifications about the same show become one within this time.
const MERGE_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
const KEPT_MS: i64 = 90 * 24 * 60 * 60 * 1000;
pub(super) const KEPT_PER_USER: i64 = 200;
/// Old news is not worth an alert when a device comes back.
const DELIVERY_LIFETIME_MS: i64 = 3 * 24 * 60 * 60 * 1000;
const ENDPOINTS_PER_USER: i64 = 20;
const MAX_BATCH: usize = 10_000;
const COLUMNS: &str = "notification_id, kind, group_key, title, body, link, library_root_id, item_ref, \
                       updated_at_ms, read_at_ms";

/// A notification about to be saved for one person.
#[derive(Debug, Clone)]
pub(super) struct Draft {
    pub user_id: UserId,
    pub kind: NotificationKind,
    /// What it is about. Unread ones with the same key are merged or replaced.
    pub group_key: String,
    pub text: DraftText,
    pub library_id: Option<LibraryId>,
}

#[derive(Debug, Clone)]
pub(super) enum DraftText {
    Fixed {
        title: String,
        body: String,
        link: String,
        /// The title whose picture to show.
        item: Option<String>,
    },
    Episodes {
        series_id: String,
        series: String,
        lines: Vec<TitleLine>,
    },
    Movies {
        library_id: LibraryId,
        lines: Vec<TitleLine>,
    },
}

impl DraftText {
    fn written(&self) -> (String, String) {
        match self {
            Self::Fixed { title, body, .. } => (title.clone(), body.clone()),
            Self::Episodes { series, lines, .. } => wording::episodes(series, lines),
            Self::Movies { lines, .. } => wording::movies(lines),
        }
    }

    /// The page to open, and the title whose picture to show.
    fn target(&self) -> (String, Option<String>) {
        let open = |item: &str| format!("/player/open/{item}");
        match self {
            Self::Fixed { link, item, .. } => (link.clone(), item.clone()),
            Self::Episodes { series_id, .. } => {
                let item = format!("series:{series_id}");
                (open(&item), Some(item))
            }
            Self::Movies { library_id, lines } => {
                let newest = lines.last().map(|line| format!("movie:{}", line.id));
                match &newest {
                    Some(movie) if lines.len() == 1 => (open(movie), newest),
                    _ => (open(&format!("library:{library_id}")), newest),
                }
            }
        }
    }

    fn lines(&self) -> &[TitleLine] {
        match self {
            Self::Fixed { .. } => &[],
            Self::Episodes { lines, .. } | Self::Movies { lines, .. } => lines,
        }
    }

    /// Adds what an earlier, still unread notification listed.
    fn include(&mut self, earlier: Vec<TitleLine>) {
        if let Self::Episodes { lines, .. } | Self::Movies { lines, .. } = self {
            let known: HashSet<_> = lines.iter().map(|line| line.id.clone()).collect();
            let mut merged: Vec<_> = earlier
                .into_iter()
                .filter(|line| !known.contains(&line.id))
                .collect();
            merged.append(lines);
            *lines = merged;
        }
    }
}

/// Where a browser's push service takes its messages, and the keys only it can read.
#[derive(Debug, Clone)]
pub(super) struct PushAddress {
    pub url: String,
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Clone)]
pub(super) struct WebPushDelivery {
    pub endpoint_id: String,
    pub notification: Notification,
    pub address: PushAddress,
    pub attempts: i64,
}

#[derive(Clone)]
pub(super) struct NotificationStore {
    datastore: StoreDatastore,
}

impl NotificationStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn write<T, F>(&self, name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, op).await })
    }

    fn execute(&self, name: &'static str, sql: &'static str, args: Vec<SqlArg>) -> Result<u64> {
        self.write(name, move |tx| {
            let args = args.clone();
            Box::pin(async move { tx.execute(sql, &args).await })
        })
    }

    fn read(&self, sql: String, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await })
    }

    pub fn cursor(&self) -> Result<u64> {
        self.read(
            "SELECT value FROM notification_state WHERE state_key = {}".into(),
            vec![SqlArg::Text(CURSOR_KEY.into())],
        )?
        .first()
        .map(|row| {
            row.text("value")?
                .parse()
                .context("read the notification position")
        })
        .transpose()
        .map(Option::unwrap_or_default)
    }

    pub fn batch(&self, batch_id: &str) -> Result<Vec<AddedTitle>> {
        let datastore = self.datastore.clone();
        let batch_id = batch_id.to_string();
        wait_for_sql(async move { load_batch(datastore.read_exec(), &batch_id, MAX_BATCH).await })
    }

    /// Saves everything one event leads to, together with the event's place in the log,
    /// so that a crash neither loses nor repeats a notification.
    pub fn save(&self, drafts: Vec<Draft>, cursor: Option<u64>, now_ms: u64) -> Result<()> {
        let now_ms = i64::try_from(now_ms)?;
        self.write("save_notifications", move |tx| {
            let drafts = drafts.clone();
            Box::pin(async move {
                for draft in drafts {
                    save_draft(tx, draft, now_ms).await?;
                }
                advance(tx, cursor).await
            })
        })
    }

    /// Forgets everything a plugin said, because its links lead nowhere once it is gone.
    pub fn remove_plugin(&self, plugin: &str) -> Result<()> {
        self.execute(
            "remove_plugin_notifications",
            "DELETE FROM notifications WHERE kind = 'plugin' AND group_key LIKE {}",
            vec![SqlArg::Text(format!("plugin:{plugin}:%"))],
        )
        .map(drop)
    }

    /// The matter is closed, so its notification no longer needs attention.
    pub fn settle(&self, group_key: String, cursor: Option<u64>, now_ms: u64) -> Result<()> {
        let now_ms = i64::try_from(now_ms)?;
        self.write("settle_notifications", move |tx| {
            let group_key = group_key.clone();
            Box::pin(async move {
                tx.execute(
                    "UPDATE notifications SET read_at_ms = {} WHERE group_key = {} AND read_at_ms IS NULL",
                    &[SqlArg::I64(now_ms), SqlArg::Text(group_key)],
                )
                .await?;
                advance(tx, cursor).await
            })
        })
    }

    /// Newest first.
    pub fn list(&self, user: UserId) -> Result<Vec<Notification>> {
        self.read(
            format!(
                "SELECT {COLUMNS} FROM notifications WHERE user_id = {{}}
                  ORDER BY updated_at_ms DESC, notification_id DESC LIMIT {{}}"
            ),
            vec![SqlArg::Text(user.to_string()), SqlArg::I64(KEPT_PER_USER)],
        )?
        .iter()
        .map(notification)
        .collect()
    }

    pub fn mark_read(&self, user: UserId, id: Option<String>, now_ms: u64) -> Result<()> {
        let now = SqlArg::I64(i64::try_from(now_ms)?);
        let user = SqlArg::Text(user.to_string());
        match id {
            Some(id) => self.execute(
                "read_notification",
                "UPDATE notifications SET read_at_ms = {}
                  WHERE user_id = {} AND notification_id = {} AND read_at_ms IS NULL",
                vec![now, user, SqlArg::Text(id)],
            ),
            None => self.execute(
                "read_notifications",
                "UPDATE notifications SET read_at_ms = {} WHERE user_id = {} AND read_at_ms IS NULL",
                vec![now, user],
            ),
        }
        .map(drop)
    }

    pub fn remove(&self, user: UserId, id: Option<String>) -> Result<()> {
        let user = SqlArg::Text(user.to_string());
        match id {
            Some(id) => self.execute(
                "remove_notification",
                "DELETE FROM notifications WHERE user_id = {} AND notification_id = {}",
                vec![user, SqlArg::Text(id)],
            ),
            None => self.execute(
                "remove_notifications",
                "DELETE FROM notifications WHERE user_id = {}",
                vec![user],
            ),
        }
        .map(drop)
    }

    pub fn preferences(&self) -> Result<HashMap<String, NotificationPreferences>> {
        self.read("SELECT * FROM notification_preferences".into(), vec![])?
            .iter()
            .map(|row| Ok((row.text("user_id")?, preferences(row)?)))
            .collect()
    }

    pub fn preferences_for(&self, user: UserId) -> Result<NotificationPreferences> {
        self.read(
            "SELECT * FROM notification_preferences WHERE user_id = {}".into(),
            vec![SqlArg::Text(user.to_string())],
        )?
        .first()
        .map(preferences)
        .transpose()
        .map(Option::unwrap_or_default)
    }

    pub fn save_preferences(
        &self,
        user: UserId,
        preferences: NotificationPreferences,
        now_ms: u64,
    ) -> Result<()> {
        self.execute(
            "save_notification_preferences",
            "INSERT INTO notification_preferences
                (user_id, new_episodes, new_movies, recordings, server_problems, plugins, updated_at_ms)
             VALUES ({}, {}, {}, {}, {}, {}, {})
             ON CONFLICT (user_id) DO UPDATE SET
                new_episodes = excluded.new_episodes, new_movies = excluded.new_movies,
                recordings = excluded.recordings, server_problems = excluded.server_problems,
                plugins = excluded.plugins,
                updated_at_ms = excluded.updated_at_ms",
            vec![
                SqlArg::Text(user.to_string()),
                SqlArg::Text(preferences.new_episodes.as_str().into()),
                SqlArg::I64(preferences.new_movies.into()),
                SqlArg::I64(preferences.recordings.into()),
                SqlArg::I64(preferences.server_problems.into()),
                SqlArg::I64(preferences.plugins.into()),
                SqlArg::I64(i64::try_from(now_ms)?),
            ],
        )
        .map(drop)
    }

    /// What people chose for one show, by account.
    pub fn series_choices(&self, series_id: &str) -> Result<HashMap<String, bool>> {
        self.read(
            "SELECT user_id, following FROM notification_series WHERE series_id = {}".into(),
            vec![SqlArg::Text(series_id.into())],
        )?
        .iter()
        .map(|row| Ok((row.text("user_id")?, row.i64("following")? != 0)))
        .collect()
    }

    pub fn choose_series(&self, user: UserId, series_id: &str, following: bool) -> Result<()> {
        self.execute(
            "follow_series",
            "INSERT INTO notification_series (user_id, series_id, following) VALUES ({}, {}, {})
             ON CONFLICT (user_id, series_id) DO UPDATE SET following = excluded.following",
            vec![
                SqlArg::Text(user.to_string()),
                SqlArg::Text(series_id.into()),
                SqlArg::I64(following.into()),
            ],
        )
        .map(drop)
    }

    /// Accounts with a show on their list, or that have watched any of it.
    pub fn series_audience(&self, series_id: &str) -> Result<HashSet<String>> {
        self.read(
            "SELECT user_id FROM user_item_data
              WHERE item_kind = 'series' AND item_id = {} AND (is_favorite = {} OR played = {})
             UNION
             SELECT d.user_id FROM user_item_data d JOIN episodes e ON e.episode_id = d.item_id
              WHERE d.item_kind = 'episode' AND e.series_id = {}
                AND (d.is_favorite = {} OR d.played = {})
             UNION
             SELECT p.user_id FROM playback_sessions p JOIN episodes e ON e.episode_id = p.item_id
              WHERE p.item_kind = 'episode' AND e.series_id = {}"
                .into(),
            vec![
                SqlArg::Text(series_id.into()),
                SqlArg::Bool(true),
                SqlArg::Bool(true),
                SqlArg::Text(series_id.into()),
                SqlArg::Bool(true),
                SqlArg::Bool(true),
                SqlArg::Text(series_id.into()),
            ],
        )?
        .iter()
        .map(|row| row.text("user_id"))
        .collect()
    }

    /// Adds a browser or app, or moves it to the account now signed in there.
    pub fn save_endpoint(
        &self,
        owner: DeviceOwner,
        kind: &'static str,
        target: String,
        keys: Option<(String, String)>,
        now_ms: u64,
    ) -> Result<()> {
        let now_ms = i64::try_from(now_ms)?;
        let (p256dh, auth_secret) = keys.unzip();
        self.write("save_notification_endpoint", move |tx| {
            let args = [
                SqlArg::Text(Uuid::now_v7().to_string()),
                SqlArg::Text(owner.user_id.to_string()),
                SqlArg::Text(owner.session_id.to_string()),
                SqlArg::Text(kind.into()),
                SqlArg::Text(target.clone()),
                SqlArg::OptText(p256dh.clone()),
                SqlArg::OptText(auth_secret.clone()),
                SqlArg::I64(now_ms),
            ];
            let user = owner.user_id.to_string();
            let session = owner.session_id.to_string();
            let target = target.clone();
            Box::pin(async move {
                // Alerts still waiting there belong to whoever used it before. One sign-in
                // has one browser or app, so a new address replaces its old one.
                tx.execute(
                    "DELETE FROM notification_endpoints
                      WHERE (target = {} AND user_id <> {}) OR (session_id = {} AND kind = {} AND target <> {})",
                    &[
                        SqlArg::Text(target.clone()),
                        SqlArg::Text(user.clone()),
                        SqlArg::Text(session),
                        SqlArg::Text(kind.into()),
                        SqlArg::Text(target),
                    ],
                )
                .await?;
                tx.execute(
                    "INSERT INTO notification_endpoints
                        (endpoint_id, user_id, session_id, kind, target, p256dh, auth_secret, created_at_ms)
                     VALUES ({}, {}, {}, {}, {}, {}, {}, {})
                     ON CONFLICT (target) DO UPDATE SET session_id = excluded.session_id,
                        p256dh = excluded.p256dh, auth_secret = excluded.auth_secret,
                        created_at_ms = excluded.created_at_ms",
                    &args,
                )
                .await?;
                tx.execute(
                    "DELETE FROM notification_endpoints WHERE user_id = {} AND endpoint_id NOT IN (
                        SELECT endpoint_id FROM notification_endpoints WHERE user_id = {}
                         ORDER BY created_at_ms DESC, endpoint_id DESC LIMIT {})",
                    &[
                        SqlArg::Text(user.clone()),
                        SqlArg::Text(user),
                        SqlArg::I64(ENDPOINTS_PER_USER),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn has_endpoint(&self, session: SessionId, kind: &str) -> Result<bool> {
        Ok(!self
            .read(
                "SELECT endpoint_id FROM notification_endpoints WHERE session_id = {} AND kind = {}"
                    .into(),
                vec![SqlArg::Text(session.to_string()), SqlArg::Text(kind.into())],
            )?
            .is_empty())
    }

    /// The browser signed in with `session`, with its endpoint id.
    pub fn browser(&self, session: SessionId) -> Result<Option<(String, PushAddress)>> {
        self.read(
            "SELECT endpoint_id, target, p256dh, auth_secret FROM notification_endpoints
              WHERE session_id = {} AND kind = 'web_push'"
                .into(),
            vec![SqlArg::Text(session.to_string())],
        )?
        .first()
        .map(|row| Ok((row.text("endpoint_id")?, push_address(row)?)))
        .transpose()
    }

    pub fn remove_session_endpoints(&self, session: SessionId, kind: &'static str) -> Result<()> {
        self.execute(
            "remove_notification_endpoints",
            "DELETE FROM notification_endpoints WHERE session_id = {} AND kind = {}",
            vec![SqlArg::Text(session.to_string()), SqlArg::Text(kind.into())],
        )
        .map(drop)
    }

    pub fn remove_endpoint(&self, endpoint_id: &str) -> Result<()> {
        self.execute(
            "remove_notification_endpoint",
            "DELETE FROM notification_endpoints WHERE endpoint_id = {}",
            vec![SqlArg::Text(endpoint_id.into())],
        )
        .map(drop)
    }

    pub fn due_web_pushes(&self, now_ms: u64, limit: usize) -> Result<Vec<WebPushDelivery>> {
        let now_ms = i64::try_from(now_ms)?;
        self.read(
            "SELECT n.notification_id, n.kind, n.group_key, n.title, n.body, n.link, n.library_root_id,
                    n.item_ref, n.updated_at_ms, n.read_at_ms,
                    e.endpoint_id, e.target, e.p256dh, e.auth_secret, d.attempts
               FROM notification_deliveries d
               JOIN notifications n ON n.notification_id = d.notification_id
               JOIN notification_endpoints e ON e.endpoint_id = d.endpoint_id
               JOIN sessions s ON s.session_id = e.session_id
               JOIN users u ON u.user_id = e.user_id
              WHERE e.kind = 'web_push' AND d.next_attempt_at_ms <= {} AND n.read_at_ms IS NULL
                AND s.revoked_at_ms IS NULL AND u.disabled = {}
              ORDER BY d.next_attempt_at_ms, d.notification_id LIMIT {}"
                .into(),
            vec![
                SqlArg::I64(now_ms),
                SqlArg::Bool(false),
                SqlArg::I64(i64::try_from(limit)?),
            ],
        )?
        .iter()
        .map(|row| {
            Ok(WebPushDelivery {
                endpoint_id: row.text("endpoint_id")?,
                notification: notification(row)?,
                address: push_address(row)?,
                attempts: row.i64("attempts")?,
            })
        })
        .collect()
    }

    pub fn finish_delivery(&self, endpoint_id: &str, notification_id: &str) -> Result<()> {
        self.execute(
            "finish_notification_delivery",
            "DELETE FROM notification_deliveries WHERE endpoint_id = {} AND notification_id = {}",
            vec![
                SqlArg::Text(endpoint_id.into()),
                SqlArg::Text(notification_id.into()),
            ],
        )
        .map(drop)
    }

    pub fn retry_delivery(
        &self,
        endpoint_id: &str,
        notification_id: &str,
        at_ms: u64,
    ) -> Result<()> {
        self.execute(
            "retry_notification_delivery",
            "UPDATE notification_deliveries SET attempts = attempts + 1, next_attempt_at_ms = {}
              WHERE endpoint_id = {} AND notification_id = {}",
            vec![
                SqlArg::I64(i64::try_from(at_ms)?),
                SqlArg::Text(endpoint_id.into()),
                SqlArg::Text(notification_id.into()),
            ],
        )
        .map(drop)
    }

    /// The account a phone app's secret belongs to, while its sign-in is still valid.
    /// The flag says whether the account may be used away from home.
    pub fn app_owner(&self, target: &str) -> Result<Option<(String, UserId, bool)>> {
        self.read(
            "SELECT e.endpoint_id, e.user_id, p.remote_access_allowed FROM notification_endpoints e
               JOIN sessions s ON s.session_id = e.session_id
               JOIN users u ON u.user_id = e.user_id
               JOIN user_policies p ON p.user_id = e.user_id
              WHERE e.kind = 'app' AND e.target = {} AND s.revoked_at_ms IS NULL AND u.disabled = {}"
                .into(),
            vec![SqlArg::Text(target.into()), SqlArg::Bool(false)],
        )?
        .first()
        .map(|row| {
            Ok((
                row.text("endpoint_id")?,
                row.text("user_id")?.parse()?,
                row.bool("remote_access_allowed")?,
            ))
        })
        .transpose()
    }

    /// Unread notifications an app has not shown yet, oldest first. `shown` are the ones
    /// it has, which are not offered again.
    pub fn collect_for_app(
        &self,
        endpoint_id: String,
        shown: Vec<String>,
        limit: usize,
        now_ms: u64,
    ) -> Result<Vec<Notification>> {
        let limit = i64::try_from(limit)?;
        let now_ms = i64::try_from(now_ms)?;
        self.write("collect_app_notifications", move |tx| {
            let endpoint_id = endpoint_id.clone();
            let shown = shown.clone();
            Box::pin(async move {
                for id in shown {
                    tx.execute(
                        "DELETE FROM notification_deliveries WHERE endpoint_id = {} AND notification_id = {}",
                        &[SqlArg::Text(endpoint_id.clone()), SqlArg::Text(id)],
                    )
                    .await?;
                }
                tx.execute(
                    "UPDATE notification_endpoints SET last_used_at_ms = {} WHERE endpoint_id = {}",
                    &[SqlArg::I64(now_ms), SqlArg::Text(endpoint_id.clone())],
                )
                .await?;
                SqlRuntime::fetch_all(
                    SqlExec::Tx(tx),
                    "SELECT n.notification_id, n.kind, n.group_key, n.title, n.body, n.link, n.library_root_id,
                            n.item_ref, n.updated_at_ms, n.read_at_ms
                       FROM notification_deliveries d
                       JOIN notifications n ON n.notification_id = d.notification_id
                      WHERE d.endpoint_id = {} AND n.read_at_ms IS NULL
                      ORDER BY n.updated_at_ms, n.notification_id LIMIT {}",
                    &[SqlArg::Text(endpoint_id), SqlArg::I64(limit)],
                )
                .await?
                .iter()
                .map(notification)
                .collect()
            })
        })
    }

    /// Forgets old notifications, late deliveries, and devices that signed out.
    pub fn prune(&self, now_ms: u64) -> Result<()> {
        let now_ms = i64::try_from(now_ms)?;
        self.write("prune_notifications", move |tx| {
            Box::pin(async move {
                tx.execute(
                    "DELETE FROM notifications WHERE updated_at_ms < {} OR notification_id IN (
                        SELECT notification_id FROM (
                            SELECT notification_id, ROW_NUMBER() OVER (
                                PARTITION BY user_id ORDER BY updated_at_ms DESC, notification_id DESC
                            ) AS place FROM notifications) AS ranked
                         WHERE place > {})",
                    &[SqlArg::I64(now_ms.saturating_sub(KEPT_MS)), SqlArg::I64(KEPT_PER_USER)],
                )
                .await?;
                tx.execute(
                    "DELETE FROM notification_deliveries WHERE notification_id IN (
                        SELECT notification_id FROM notifications
                         WHERE updated_at_ms < {} OR read_at_ms IS NOT NULL)",
                    &[SqlArg::I64(now_ms.saturating_sub(DELIVERY_LIFETIME_MS))],
                )
                .await?;
                tx.execute(
                    "DELETE FROM notification_endpoints WHERE session_id IN (
                        SELECT session_id FROM sessions WHERE revoked_at_ms IS NOT NULL)",
                    &[],
                )
                .await?;
                Ok(())
            })
        })
    }
}

async fn advance(tx: &mut SqlTx<'_>, cursor: Option<u64>) -> Result<()> {
    if let Some(cursor) = cursor {
        tx.execute(
            "INSERT INTO notification_state (state_key, value) VALUES ({}, {})
             ON CONFLICT (state_key) DO UPDATE SET value = excluded.value",
            &[
                SqlArg::Text(CURSOR_KEY.into()),
                SqlArg::Text(cursor.to_string()),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn save_draft(tx: &mut SqlTx<'_>, mut draft: Draft, now_ms: i64) -> Result<()> {
    let earlier = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT notification_id, detail_json FROM notifications
          WHERE user_id = {} AND group_key = {} AND read_at_ms IS NULL AND updated_at_ms > {}
          ORDER BY updated_at_ms DESC LIMIT 1",
        &[
            SqlArg::Text(draft.user_id.to_string()),
            SqlArg::Text(draft.group_key.clone()),
            SqlArg::I64(now_ms.saturating_sub(MERGE_WINDOW_MS)),
        ],
    )
    .await?;
    if let Some(row) = &earlier {
        draft
            .text
            .include(serde_json::from_str(&row.text("detail_json")?)?);
        tx.execute(
            "DELETE FROM notifications WHERE notification_id = {}",
            &[SqlArg::Text(row.text("notification_id")?)],
        )
        .await?;
    }
    let (title, body) = draft.text.written();
    let (link, item_ref) = draft.text.target();
    let id = Uuid::now_v7().to_string();
    tx.execute(
        "INSERT INTO notifications (notification_id, user_id, kind, group_key, title, body, link,
            library_root_id, item_ref, detail_json, created_at_ms, updated_at_ms)
         VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
        &[
            SqlArg::Text(id.clone()),
            SqlArg::Text(draft.user_id.to_string()),
            SqlArg::Text(draft.kind.as_str().into()),
            SqlArg::Text(draft.group_key),
            SqlArg::Text(title),
            SqlArg::Text(body),
            SqlArg::Text(link),
            SqlArg::OptText(draft.library_id.map(|id| id.to_string())),
            SqlArg::OptText(item_ref),
            SqlArg::Text(serde_json::to_string(draft.text.lines())?),
            SqlArg::I64(now_ms),
            SqlArg::I64(now_ms),
        ],
    )
    .await?;
    tx.execute(
        "INSERT INTO notification_deliveries (endpoint_id, notification_id, attempts, next_attempt_at_ms)
         SELECT endpoint_id, {}, 0, {} FROM notification_endpoints WHERE user_id = {}",
        &[
            SqlArg::Text(id),
            SqlArg::I64(now_ms),
            SqlArg::Text(draft.user_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

fn preferences(row: &SqlRow) -> Result<NotificationPreferences> {
    Ok(NotificationPreferences {
        new_episodes: EpisodeAlerts::parse(&row.text("new_episodes")?)
            .context("unknown episode alert setting")?,
        new_movies: row.i64("new_movies")? != 0,
        recordings: row.i64("recordings")? != 0,
        server_problems: row.i64("server_problems")? != 0,
        plugins: row.i64("plugins")? != 0,
    })
}

fn push_address(row: &SqlRow) -> Result<PushAddress> {
    Ok(PushAddress {
        url: row.text("target")?,
        p256dh: row.opt_text("p256dh")?.unwrap_or_default(),
        auth: row.opt_text("auth_secret")?.unwrap_or_default(),
    })
}

fn notification(row: &SqlRow) -> Result<Notification> {
    Ok(Notification {
        id: row.text("notification_id")?,
        kind: NotificationKind::parse(&row.text("kind")?).context("unknown notification kind")?,
        group: row.text("group_key")?,
        title: row.text("title")?,
        body: row.text("body")?,
        link: row.text("link")?,
        library_id: row
            .opt_text("library_root_id")?
            .map(|id| id.parse())
            .transpose()?,
        item_ref: row.opt_text("item_ref")?,
        updated_at_ms: u64::try_from(row.i64("updated_at_ms")?)?,
        read: row.opt_i64("read_at_ms")?.is_some(),
    })
}
