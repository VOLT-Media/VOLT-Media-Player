//! Works out what is worth telling people about and records it once, in the event log.

mod problems;
#[cfg(test)]
mod tests;
mod titles;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::common::time::TimestampMs;

pub use problems::OpenProblem;
pub(crate) use titles::load_batch;

use crate::event_bus::EventBus;
use crate::persistence::event_store::EventLogStore;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::StoreDatastore;

const TITLES_INTERVAL: Duration = Duration::from_secs(20);
const PROBLEMS_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct ServerEventsService {
    datastore: StoreDatastore,
    event_log: EventLogStore,
    event_bus: Arc<EventBus>,
}

impl std::fmt::Debug for ServerEventsService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerEventsService")
            .finish_non_exhaustive()
    }
}

impl ServerEventsService {
    pub fn new(datastore: StoreDatastore, event_bus: Arc<EventBus>) -> Self {
        Self {
            event_log: EventLogStore::new(datastore.clone()),
            datastore,
            event_bus,
        }
    }

    pub fn record<T: Serialize>(&self, topic: &str, payload: &T) -> Result<()> {
        let event_log = self.event_log.clone();
        let topic = topic.to_string();
        let payload = serde_json::to_value(payload)?;
        let event =
            wait_for_sql(async move { event_log.insert_event_value(topic, None, payload).await })?;
        self.event_bus.publish_committed(event)
    }

    /// `storage` lists the folders VOLT itself writes to.
    pub fn spawn(
        &self,
        storage: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static,
        shutdown: watch::Receiver<bool>,
    ) -> Vec<JoinHandle<()>> {
        let titles = self.clone();
        let service = self.clone();
        let mut monitor = problems::ProblemMonitor::default();
        vec![
            spawn_loop(
                TITLES_INTERVAL,
                shutdown.clone(),
                "new title check",
                move || {
                    titles.announce_new_titles(titles::Settling::default(), TimestampMs::now().0)
                },
            ),
            // Apart from the titles, because a lost network folder can stall this one.
            spawn_loop(
                PROBLEMS_INTERVAL,
                shutdown,
                "server problem check",
                move || service.check_problems(&mut monitor, &storage()),
            ),
        ]
    }
}

/// Runs `work` on a blocking thread every `interval`, one run at a time, until shutdown.
pub(crate) fn spawn_loop(
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
    name: &'static str,
    work: impl FnMut() -> Result<()> + Send + 'static,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut work = Some(work);
        let mut clock = tokio::time::interval(interval);
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        while let Some(mut current) = work.take() {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        return;
                    }
                    work = Some(current);
                    continue;
                }
                _ = clock.tick() => {}
            }
            let run = tokio::task::spawn_blocking(move || {
                if let Err(error) = current() {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "{name} failed and will run again"
                    );
                }
                current
            });
            tokio::select! {
                // A stalled network folder must not hold up a shutdown.
                _ = shutdown.wait_for(|stop| *stop) => return,
                finished = run => match finished {
                    Ok(current) => work = Some(current),
                    Err(error) => tracing::error!(%error, "{name} stopped"),
                },
            }
        }
    })
}
