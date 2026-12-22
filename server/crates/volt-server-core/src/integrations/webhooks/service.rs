use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use tokio::sync::{Notify, watch};
use tokio::task::{JoinHandle, JoinSet};
use url::Url;

use super::message::{new_secret, render, signature_headers};
use super::store::{Due, Outcome, WebhookStore};
use super::{Delivery, DeliveryState, Webhook, WebhookFormat, WebhookInput, WebhookSecret};
use crate::configuration::service::ConfigurationService;
use crate::integrations::{now_ms, outbound};
use crate::persistence::sql::runtime::StoreDatastore;

/// How long to wait after each failed attempt. The last failure is final.
const RETRY_AFTER: [Duration; 6] = [
    Duration::from_secs(10),
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(2 * 60 * 60),
    Duration::from_secs(6 * 60 * 60),
];
const CHECK_INTERVAL: Duration = Duration::from_secs(5);
const DEFAULT_SERVER_NAME: &str = "VOLT";

#[derive(Clone)]
pub struct WebhookService {
    store: WebhookStore,
    configuration: ConfigurationService,
    own_port: Arc<AtomicU16>,
    wake: Arc<Notify>,
}

impl std::fmt::Debug for WebhookService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("WebhookService").finish_non_exhaustive()
    }
}

impl WebhookService {
    pub fn new(datastore: StoreDatastore, configuration: ConfigurationService, own_port: u16) -> Self {
        Self {
            store: WebhookStore::new(datastore),
            configuration,
            own_port: Arc::new(AtomicU16::new(own_port)),
            wake: Arc::default(),
        }
    }

    /// The port the web server really listens on, which can differ from the settings.
    pub(crate) fn set_own_port(&self, port: u16) {
        self.own_port.store(port, Ordering::Relaxed);
    }

    pub fn list(&self) -> Result<Vec<Webhook>> {
        self.store.list()
    }

    pub fn deliveries(&self, webhook_id: &str) -> Result<Vec<Delivery>> {
        self.store.deliveries(webhook_id)
    }

    pub async fn create(&self, input: WebhookInput) -> Result<WebhookSecret> {
        let input = self.checked(input).await?;
        let secret = new_secret()?;
        let id = self.store.create(input, secret.clone())?;
        Ok(WebhookSecret { id, secret })
    }

    pub async fn update(&self, id: &str, input: WebhookInput) -> Result<()> {
        let input = self.checked(input).await?;
        found(self.store.update(id, input)?)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        found(self.store.delete(id)?)
    }

    pub fn replace_secret(&self, id: &str) -> Result<WebhookSecret> {
        let secret = new_secret()?;
        found(self.store.set_secret(id, &secret)?)?;
        Ok(WebhookSecret { id: id.to_string(), secret })
    }

    /// Sends a test right away, once, and reports how it went.
    pub async fn test(&self, id: &str) -> Result<Delivery> {
        let due = self
            .store
            .insert_test(id, &self.server_name())?
            .context("That webhook no longer exists.")?;
        let mut outcome = self.send(&due).await;
        if outcome.state == DeliveryState::Pending {
            outcome.state = DeliveryState::Failed;
        }
        self.store.finish(&due.webhook_id, &due.delivery_id, outcome)?;
        self.store
            .deliveries(id)?
            .into_iter()
            .find(|delivery| delivery.id == due.delivery_id)
            .context("That webhook no longer exists.")
    }

    pub fn resend(&self, delivery_id: &str) -> Result<()> {
        if !self.store.resend(delivery_id)? {
            bail!("That delivery can’t be sent again. Check that the webhook is turned on.");
        }
        self.wake.notify_one();
        Ok(())
    }

    pub(in crate::integrations) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(in crate::integrations) fn server_name(&self) -> String {
        self.configuration
            .override_value("system")
            .ok()
            .flatten()
            .and_then(|value| Some(value.get("ServerName")?.as_str()?.trim().to_string()))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| DEFAULT_SERVER_NAME.to_string())
    }

    async fn checked(&self, input: WebhookInput) -> Result<WebhookInput> {
        let mut input = input.cleaned()?;
        let url = outbound::parse_address(&input.url)?;
        // One that is off can be saved while its receiver isn't there yet.
        if input.enabled {
            self.destination(&url, input.allow_home_network).await?;
        }
        input.url = url.into();
        Ok(input)
    }

    /// VOLT trusts requests from this computer more than others, so it never sends
    /// any to itself, whatever name the address goes by.
    async fn destination(&self, url: &Url, allow_home_network: bool) -> Result<outbound::Destination> {
        let destination = outbound::resolve(url, allow_home_network).await?;
        if destination.is_on_this_computer(self.own_port.load(Ordering::Relaxed)) {
            bail!("That address is this VOLT server itself.");
        }
        Ok(destination)
    }

    async fn send(&self, due: &Due) -> Outcome {
        let result = self.attempt(due).await;
        let (status, retry_after, error) = match result {
            Ok(answer) if (200..300).contains(&answer.status) => {
                return Outcome {
                    state: DeliveryState::Delivered,
                    next_attempt_at_ms: now_ms(),
                    response_status: Some(answer.status),
                    error: None,
                };
            }
            Ok(answer) => (Some(answer.status), answer.retry_after, describe(answer.status)),
            Err(error) => (None, None, error.to_string()),
        };
        let wait = usize::try_from(due.attempts)
            .ok()
            .and_then(|attempt| RETRY_AFTER.get(attempt))
            // 410 is how a receiver says it is gone for good.
            .filter(|_| status != Some(410));
        Outcome {
            state: if wait.is_some() { DeliveryState::Pending } else { DeliveryState::Failed },
            next_attempt_at_ms: wait.map_or_else(now_ms, |wait| {
                let wait = retry_after.unwrap_or_default().max(*wait);
                now_ms().saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
            }),
            response_status: status,
            error: Some(error),
        }
    }

    async fn attempt(&self, due: &Due) -> Result<outbound::Answer> {
        let url = outbound::parse_address(&due.url)?;
        let destination = self.destination(&url, due.allow_home_network).await?;
        let body = render(due.format, &due.body, &due.summary);
        let headers = match due.format {
            WebhookFormat::Json => {
                signature_headers(&due.secret, &due.delivery_id, now_ms() / 1000, &body)?
            }
            _ => Vec::new(),
        };
        destination.post(&headers, body).await
    }

    /// Sends what is due. Each webhook has one request at a time, so a slow receiver
    /// delays only itself.
    pub(in crate::integrations) fn spawn(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            let busy = Arc::new(Mutex::new(HashSet::<String>::new()));
            let mut sending = JoinSet::new();
            while !*shutdown.borrow() {
                match service.store.due() {
                    Ok(due) => {
                        for due in due {
                            if !busy.lock().insert(due.webhook_id.clone()) {
                                continue;
                            }
                            let slot = BusySlot(busy.clone(), due.webhook_id.clone());
                            let service = service.clone();
                            sending.spawn(async move {
                                let outcome = service.send(&due).await;
                                if let Err(error) =
                                    service.store.finish(&due.webhook_id, &due.delivery_id, outcome)
                                {
                                    tracing::warn!(%error, "could not save a webhook delivery");
                                    // Don't repeat a request in a tight loop.
                                    tokio::time::sleep(CHECK_INTERVAL).await;
                                }
                                drop(slot);
                            });
                        }
                    }
                    Err(error) => tracing::warn!(%error, "could not read webhook deliveries"),
                }
                tokio::select! {
                    Some(_) = sending.join_next() => {}
                    _ = service.wake.notified() => {}
                    _ = tokio::time::sleep(CHECK_INTERVAL) => {}
                    changed = shutdown.changed() => if changed.is_err() { return },
                }
            }
        })
    }
}

struct BusySlot(Arc<Mutex<HashSet<String>>>, String);

impl Drop for BusySlot {
    fn drop(&mut self) {
        self.0.lock().remove(&self.1);
    }
}

fn found(changed: bool) -> Result<()> {
    if !changed {
        bail!("That webhook no longer exists.");
    }
    Ok(())
}

fn describe(status: u16) -> String {
    match status {
        300..=399 => "It sent VOLT to another address. Enter the final address instead.".to_string(),
        401 | 403 => format!("It refused the message (HTTP {status}). Check that the address is complete."),
        404 | 410 => format!("Nothing is listening at that address (HTTP {status})."),
        429 => "It asked VOLT to slow down.".to_string(),
        500..=599 => format!("It had a problem of its own (HTTP {status})."),
        _ => format!("It didn’t accept the message (HTTP {status})."),
    }
}
