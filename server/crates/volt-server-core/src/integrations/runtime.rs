//! Follows the event log for webhooks and Trakt.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::audit::SIGN_IN_FAILED_TOPIC;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::events::USER_CREATED_TOPIC;
use volt_model::personalization::{USER_ITEM_DATA_UPDATED_TOPIC, UserItemDataUpdated};
use volt_model::playback::session::{PlaybackEnded, PlaybackProgressReported, PlaybackStarted};
use volt_model::playback::{
    PLAYBACK_ENDED_TOPIC, PLAYBACK_PROGRESS_REPORTED_TOPIC, PLAYBACK_STARTED_TOPIC,
};
use volt_model::server_events::{
    LIBRARY_TITLES_ADDED_TOPIC, RECORDING_COMPLETED_TOPIC, RECORDING_FAILED_TOPIC,
    SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC,
};

use super::media::{Playback, load_playback, text};
use super::trakt::{self, TraktService};
use super::webhooks::message::Message;
use super::webhooks::{self, WebhookService};
use super::now_ms;
use crate::event_bus::EventBus;
use crate::persistence::event_store::EventLogStore;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx, StoreDatastore};

const CURSOR: &str = "integrations";
const BATCH: u32 = 200;
/// Groups a burst of events into one read.
const SETTLE: Duration = Duration::from_millis(200);
const CHECK_INTERVAL: Duration = Duration::from_secs(10);
/// A play that ends normally gets its own event within this time.
const ENDED_QUIETLY_AFTER_MS: i64 = 20_000;
/// Players report every few seconds, also while paused. After this long without a word
/// the device is off or its tab is closed.
const SILENT_AFTER_MS: i64 = 90_000;

const TOPICS: [&str; 11] = [
    PLAYBACK_STARTED_TOPIC,
    PLAYBACK_PROGRESS_REPORTED_TOPIC,
    PLAYBACK_ENDED_TOPIC,
    USER_ITEM_DATA_UPDATED_TOPIC,
    LIBRARY_TITLES_ADDED_TOPIC,
    RECORDING_COMPLETED_TOPIC,
    RECORDING_FAILED_TOPIC,
    SERVER_PROBLEM_RAISED_TOPIC,
    SERVER_PROBLEM_CLEARED_TOPIC,
    USER_CREATED_TOPIC,
    SIGN_IN_FAILED_TOPIC,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaybackChange {
    Started,
    Paused,
    Resumed,
    Stopped,
}

/// Which senders have something new to do.
#[derive(Debug, Clone, Copy, Default)]
struct Queued {
    webhooks: bool,
    trakt: bool,
}

#[derive(Clone)]
pub struct IntegrationRuntime {
    datastore: StoreDatastore,
    event_log: EventLogStore,
    event_bus: Arc<EventBus>,
    webhooks: WebhookService,
    trakt: TraktService,
}

impl std::fmt::Debug for IntegrationRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("IntegrationRuntime").finish_non_exhaustive()
    }
}

impl IntegrationRuntime {
    pub fn new(
        datastore: StoreDatastore,
        event_bus: Arc<EventBus>,
        webhooks: WebhookService,
        trakt: TraktService,
    ) -> Self {
        Self {
            event_log: EventLogStore::new(datastore.clone()),
            datastore,
            event_bus,
            webhooks,
            trakt,
        }
    }

    pub fn webhooks(&self) -> &WebhookService {
        &self.webhooks
    }

    pub fn trakt(&self) -> &TraktService {
        &self.trakt
    }

    pub fn spawn(&self, shutdown: watch::Receiver<bool>) -> Vec<JoinHandle<()>> {
        vec![
            self.spawn_reader(shutdown.clone()),
            self.webhooks.spawn(shutdown.clone()),
            self.trakt.spawn(shutdown),
        ]
    }

    fn spawn_reader(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut events = runtime.event_bus.subscribe();
            while !*shutdown.borrow() {
                match runtime.read_new_events() {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(error = format!("{error:#}"), "could not read events for webhooks and Trakt");
                    }
                }
                tokio::select! {
                    event = events.recv() => match event {
                        Err(RecvError::Closed) => return,
                        _ => {
                            tokio::time::sleep(SETTLE).await;
                            while !matches!(events.try_recv(), Err(TryRecvError::Empty | TryRecvError::Closed)) {}
                        }
                    },
                    _ = tokio::time::sleep(CHECK_INTERVAL) => {}
                    changed = shutdown.changed() => if changed.is_err() { return },
                }
            }
        })
    }

    /// Handles the events that are new since the last call. Returns whether there may
    /// be more waiting.
    pub fn read_new_events(&self) -> Result<bool> {
        let Some(cursor) = self.cursor()? else {
            return Ok(false);
        };
        let events = self.event_log.list_settled_events_after_topics(cursor, &TOPICS, BATCH)?;
        let more = events.len() == BATCH as usize;
        let server_name = self.webhooks.server_name();
        let mut queued = Queued::default();
        for event in events {
            let one = self.transaction("handle_integration_event", {
                let (event, server_name) = (Arc::new(event), server_name.clone());
                move |tx| {
                    let (event, server_name) = (event.clone(), server_name.clone());
                    Box::pin(async move {
                        let queued = handle(tx, &event, &server_name).await?;
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "UPDATE integration_cursors SET sequence = {} WHERE name = {}",
                            &[SqlArg::I64(i64::try_from(event.sequence)?), text(CURSOR)],
                        )
                        .await?;
                        Ok(queued)
                    })
                }
            })?;
            queued.webhooks |= one.webhooks;
            queued.trakt |= one.trakt;
        }
        if !more {
            let one = self.transaction("stop_abandoned_playback", move |tx| {
                let server_name = server_name.clone();
                Box::pin(async move { stop_abandoned(tx, &server_name).await })
            })?;
            queued.webhooks |= one.webhooks;
            queued.trakt |= one.trakt;
        }
        if queued.webhooks {
            self.webhooks.wake();
        }
        if queued.trakt {
            self.trakt.wake();
        }
        Ok(more)
    }

    /// Where reading left off. The first time there is nothing to report: what
    /// happened before webhooks existed is old news.
    fn cursor(&self) -> Result<Option<u64>> {
        let datastore = self.datastore.clone();
        let event_log = self.event_log.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT sequence FROM integration_cursors WHERE name = {}",
                &[text(CURSOR)],
            )
            .await?;
            if let Some(row) = row {
                return Ok(Some(u64::try_from(row.i64("sequence")?)?));
            }
            let latest = i64::try_from(event_log.next_sequence().await?.saturating_sub(1))?;
            SqlRuntime::run_in_transaction(&datastore, "start_integration_cursor", move |tx| {
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO integration_cursors (name, sequence) VALUES ({}, {})",
                        &[text(CURSOR), SqlArg::I64(latest)],
                    )
                    .await
                })
            })
            .await?;
            Ok(None)
        })
    }

    fn transaction<F>(&self, name: &'static str, body: F) -> Result<Queued>
    where
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> crate::persistence::sql::runtime::TxFuture<'tx, Queued>
            + Send
            + Sync
            + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, body).await })
    }
}

fn payload<T: serde::de::DeserializeOwned>(event: &EventEnvelope) -> Option<T> {
    serde_json::from_value(event.payload.clone())
        .inspect_err(|error| tracing::warn!(%error, topic = event.topic.0.as_str(), "skipped an event with unknown contents"))
        .ok()
}

async fn handle(tx: &mut SqlTx<'_>, event: &EventEnvelope, server_name: &str) -> Result<Queued> {
    let at_ms = i64::try_from(event.occurred_at.0)?;
    match event.topic.0.as_str() {
        PLAYBACK_STARTED_TOPIC => {
            let Some(started) = payload::<PlaybackStarted>(event) else {
                return Ok(Queued::default());
            };
            let id = started.playback_session_id.to_string();
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                "INSERT INTO integration_playback (playback_session_id)
                 SELECT playback_session_id FROM playback_sessions WHERE playback_session_id = {}
                 ON CONFLICT (playback_session_id) DO NOTHING",
                &[text(&id)],
            )
            .await?;
            announce(tx, PlaybackChange::Started, &id, Some(started.position_ms), at_ms, server_name).await
        }
        PLAYBACK_PROGRESS_REPORTED_TOPIC => {
            let Some(progress) = payload::<PlaybackProgressReported>(event) else {
                return Ok(Queued::default());
            };
            let Some(paused) = progress.is_paused else {
                return Ok(Queued::default());
            };
            let id = progress.playback_session_id.to_string();
            if !paused && carries_on(tx, &id).await? {
                return announce(tx, PlaybackChange::Started, &id, Some(progress.position_ms), at_ms, server_name).await;
            }
            let changed = SqlRuntime::execute(
                SqlExec::Tx(tx),
                "UPDATE integration_playback SET is_paused = {}
                  WHERE playback_session_id = {} AND is_paused <> {}",
                &[SqlArg::I64(paused.into()), text(&id), SqlArg::I64(paused.into())],
            )
            .await?;
            if changed == 0 {
                return Ok(Queued::default());
            }
            let change = if paused { PlaybackChange::Paused } else { PlaybackChange::Resumed };
            announce(tx, change, &id, Some(progress.position_ms), at_ms, server_name).await
        }
        PLAYBACK_ENDED_TOPIC => {
            let Some(ended) = payload::<PlaybackEnded>(event) else {
                return Ok(Queued::default());
            };
            let id = ended.playback_session_id.to_string();
            stop(tx, &id, Some(ended.position_ms), at_ms, server_name).await
        }
        USER_ITEM_DATA_UPDATED_TOPIC => {
            let Some(data) = payload::<UserItemDataUpdated>(event) else {
                return Ok(Queued::default());
            };
            Ok(Queued { webhooks: false, trakt: trakt::on_item_tx(tx, &data).await? })
        }
        _ => Ok(Queued {
            webhooks: match Message::from_event(event) {
                Some(message) => webhooks::enqueue_tx(tx, &message, server_name, at_ms).await?,
                None => false,
            },
            trakt: false,
        }),
    }
}

/// Whether a play that was given up on is back, for example after a laptop slept.
async fn carries_on(tx: &mut SqlTx<'_>, session_id: &str) -> Result<bool> {
    let added = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO integration_playback (playback_session_id)
         SELECT playback_session_id FROM playback_sessions
          WHERE playback_session_id = {} AND stopped_at_ms IS NULL AND last_heartbeat_at_ms >= {}
         ON CONFLICT (playback_session_id) DO NOTHING",
        &[text(session_id), SqlArg::I64(now_ms() - SILENT_AFTER_MS)],
    )
    .await?;
    Ok(added > 0)
}

/// Only a play that was announced as started is announced as stopped, and only once.
async fn stop(
    tx: &mut SqlTx<'_>,
    session_id: &str,
    position_ms: Option<u64>,
    at_ms: i64,
    server_name: &str,
) -> Result<Queued> {
    let known = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM integration_playback WHERE playback_session_id = {}",
        &[text(session_id)],
    )
    .await?;
    if known == 0 {
        return Ok(Queued::default());
    }
    announce(tx, PlaybackChange::Stopped, session_id, position_ms, at_ms, server_name).await
}

async fn announce(
    tx: &mut SqlTx<'_>,
    change: PlaybackChange,
    session_id: &str,
    position_ms: Option<u64>,
    at_ms: i64,
    server_name: &str,
) -> Result<Queued> {
    let Some(mut playback) = load_playback(tx, session_id).await? else {
        return Ok(Queued::default());
    };
    if let Some(position_ms) = position_ms {
        playback.position_ms = position_ms;
    }
    Ok(Queued {
        webhooks: announce_to_webhooks(tx, change, &playback, at_ms, server_name).await?,
        trakt: trakt::on_playback_tx(tx, change, &playback, at_ms).await?,
    })
}

async fn announce_to_webhooks(
    tx: &mut SqlTx<'_>,
    change: PlaybackChange,
    playback: &Playback,
    at_ms: i64,
    server_name: &str,
) -> Result<bool> {
    webhooks::enqueue_tx(tx, &Message::playback(change, playback), server_name, at_ms).await
}

/// A device that is switched off or loses its connection never says that it stopped.
/// The session stays open for a while so that it can carry on; what others are told is
/// that it stopped when it was last heard from.
async fn stop_abandoned(tx: &mut SqlTx<'_>, server_name: &str) -> Result<Queued> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "SELECT i.playback_session_id, CAST(p.last_heartbeat_at_ms AS BIGINT) AS last_heartbeat_at_ms
           FROM integration_playback i
           JOIN playback_sessions p ON p.playback_session_id = i.playback_session_id
          WHERE p.stopped_at_ms < {} OR p.last_heartbeat_at_ms < {}",
        &[SqlArg::I64(now_ms() - ENDED_QUIETLY_AFTER_MS), SqlArg::I64(now_ms() - SILENT_AFTER_MS)],
    )
    .await?;
    let mut queued = Queued::default();
    for row in rows {
        let id = row.text("playback_session_id")?;
        let one = stop(tx, &id, None, row.i64("last_heartbeat_at_ms")?, server_name).await?;
        queued.webhooks |= one.webhooks;
        queued.trakt |= one.trakt;
    }
    Ok(queued)
}
