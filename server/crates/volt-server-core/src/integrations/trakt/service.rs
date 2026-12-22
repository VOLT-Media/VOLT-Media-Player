use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;
use volt_model::identity::ids::UserId;

use super::client::{Poll, Tokens, TraktClient, TraktError, TraktResult};
use super::messages::{Request, history};
use super::store::TraktStore;
use super::sync::{self, LastActivities, WatchedMovie, WatchedShow};
use super::{TraktLink, TraktOptions, TraktServerSettings, TraktStatus};
use crate::config::AppConfig;
use crate::configuration::service::ConfigurationService;
use crate::event_bus::EventBus;
use crate::integrations::{now_ms, outbound};
use crate::persistence::sql::runtime::StoreDatastore;
use crate::personalization::store::PersonalizationStore;

const SETTINGS_SECTION: &str = "volt-trakt";
/// A Client ID for official builds, so that server owners don't need their own.
const BUILT_IN_CLIENT_ID: Option<&str> = option_env!("VOLT_TRAKT_CLIENT_ID");

/// Trakt allows one change per second for each person.
const BETWEEN_CHANGES: Duration = Duration::from_millis(1_100);
const CHECK_INTERVAL: Duration = Duration::from_secs(30);
const SYNC_EVERY_MS: i64 = 60 * 60 * 1_000;
const SEND_BATCH: usize = 100;
/// Tokens last a week. Renewing a day early survives a short outage.
const RENEW_BEFORE_MS: i64 = 24 * 60 * 60 * 1_000;
const LONGEST_LINK_WAIT: Duration = Duration::from_secs(30 * 60);

const APP_REFUSED: &str = "Trakt doesn’t accept this server’s Client ID. Ask the server owner to check it under Trakt in the server settings.";
const PLAN_LIMIT: &str = "Your Trakt plan doesn’t allow another app or more entries. Disconnect an app you no longer use on Trakt’s site, then try again.";
const UNREACHABLE: &str = "Trakt can’t be reached right now. VOLT keeps trying.";

#[derive(Clone)]
pub struct TraktService {
    store: TraktStore,
    client: TraktClient,
    configuration: ConfigurationService,
    personalization: PersonalizationStore,
    event_bus: Arc<EventBus>,
    links: Arc<Mutex<HashMap<UserId, PendingLink>>>,
    /// Refresh tokens work once, so only one renewal may run at a time.
    renewing: Arc<tokio::sync::Mutex<()>>,
    jobs_waiting: Arc<Notify>,
    sync_wanted: Arc<Notify>,
}

struct PendingLink {
    attempt: Uuid,
    link: TraktLink,
}

#[derive(Deserialize)]
struct UserSettings {
    user: SettingsUser,
}

#[derive(Deserialize)]
struct SettingsUser {
    username: String,
}

impl std::fmt::Debug for TraktService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("TraktService").finish_non_exhaustive()
    }
}

fn provided_client_id() -> Option<String> {
    std::env::var("VOLT_TRAKT_CLIENT_ID")
        .ok()
        .or_else(|| BUILT_IN_CLIENT_ID.map(str::to_string))
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

impl TraktService {
    pub fn new(
        config: &AppConfig,
        datastore: StoreDatastore,
        configuration: ConfigurationService,
        personalization: PersonalizationStore,
        event_bus: Arc<EventBus>,
    ) -> Result<Self> {
        Ok(Self {
            store: TraktStore::new(datastore),
            client: TraktClient::new(
                config.trakt_api_base_url.as_deref(),
                config.trakt_auth_base_url.as_deref(),
            )?,
            configuration,
            personalization,
            event_bus,
            links: Arc::default(),
            renewing: Arc::default(),
            jobs_waiting: Arc::default(),
            sync_wanted: Arc::default(),
        })
    }

    fn entered_client_id(&self) -> Result<Option<String>> {
        Ok(self
            .configuration
            .override_value(SETTINGS_SECTION)?
            .and_then(|value| Some(value.get("clientId")?.as_str()?.to_string()))
            .filter(|id| !id.is_empty()))
    }

    fn client_id(&self) -> Result<Option<String>> {
        Ok(self.entered_client_id()?.or_else(provided_client_id))
    }

    pub fn server_settings(&self) -> Result<TraktServerSettings> {
        Ok(TraktServerSettings {
            client_id: self.entered_client_id()?,
            provided: provided_client_id().is_some(),
            linked_accounts: self.store.account_count()?,
        })
    }

    /// Asks Trakt whether it knows the Client ID before saving it. An empty one
    /// removes what was entered.
    pub async fn set_client_id(&self, client_id: &str) -> Result<TraktServerSettings> {
        let client_id = client_id.trim();
        let before = self.client_id()?;
        if !client_id.is_empty() {
            if client_id.len() > 200 || !client_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)) {
                bail!("That isn’t a Trakt Client ID. Copy the whole Client ID from your app’s page on Trakt.");
            }
            match self.client.device_code(client_id).await {
                Ok(_) => {}
                Err(TraktError::AppRefused | TraktError::SignInExpired | TraktError::Rejected(_)) => {
                    bail!("Trakt doesn’t know that Client ID. Copy the whole Client ID from your app’s page on Trakt.")
                }
                Err(_) => bail!("Trakt can’t be reached right now, so the Client ID couldn’t be checked. Try again in a few minutes."),
            }
        }
        self.configuration.save_override(SETTINGS_SECTION, json!({ "clientId": client_id }))?;
        if self.client_id()? != before {
            self.links.lock().clear();
            self.store.require_relink_for_everyone()?;
        }
        self.server_settings()
    }

    pub fn status(&self, user_id: UserId) -> Result<TraktStatus> {
        Ok(TraktStatus {
            available: self.client_id()?.is_some(),
            account: self.store.account(user_id)?,
            link: self.links.lock().get(&user_id).map(|pending| pending.link.clone()),
        })
    }

    /// Gets a code for the person to enter on Trakt's site, and waits for it in the
    /// background.
    pub async fn start_link(&self, user_id: UserId) -> Result<TraktStatus> {
        let client_id = self
            .client_id()?
            .context("Trakt isn’t set up on this server yet. Ask the server owner.")?;
        let code = match self.client.device_code(&client_id).await {
            Ok(code) => code,
            Err(TraktError::AppRefused) => bail!(APP_REFUSED),
            Err(TraktError::SlowDown(_)) => bail!("Trakt is busy. Try again in a minute."),
            Err(_) => bail!("Trakt can’t be reached right now. Try again in a few minutes."),
        };
        // It becomes a link in the browser, so it has to be a web address.
        let verification_url = outbound::parse_address(&code.verification_url)
            .context("Trakt’s answer was not understood.")?
            .to_string();
        let lasts = Duration::from_secs(code.expires_in).min(LONGEST_LINK_WAIT);
        let attempt = Uuid::now_v7();
        self.links.lock().insert(user_id, PendingLink {
            attempt,
            link: TraktLink::Waiting {
                user_code: code.user_code,
                verification_url,
                expires_at_ms: now_ms() + i64::try_from(lasts.as_millis())?,
            },
        });
        let service = self.clone();
        let interval = Duration::from_secs(code.interval.clamp(1, 60));
        tokio::spawn(async move {
            let result = tokio::time::timeout(
                lasts,
                service.wait_for_approval(user_id, attempt, &client_id, &code.device_code, interval),
            )
            .await
            .unwrap_or_else(|_| Err("The code has expired. Start again to get a new one.".to_string()));
            let mut links = service.links.lock();
            if links.get(&user_id).is_none_or(|pending| pending.attempt != attempt) {
                return;
            }
            match result {
                Ok(()) => {
                    links.remove(&user_id);
                    service.sync_wanted.notify_one();
                }
                Err(message) => {
                    links.insert(user_id, PendingLink { attempt, link: TraktLink::Failed { message } });
                }
            }
        });
        self.status(user_id)
    }

    fn is_current(&self, user_id: UserId, attempt: Uuid) -> bool {
        self.links.lock().get(&user_id).is_some_and(|pending| pending.attempt == attempt)
    }

    async fn wait_for_approval(
        &self,
        user_id: UserId,
        attempt: Uuid,
        client_id: &str,
        device_code: &str,
        mut interval: Duration,
    ) -> Result<(), String> {
        let tokens = loop {
            tokio::time::sleep(interval).await;
            if !self.is_current(user_id, attempt) {
                return Ok(());
            }
            match self.client.poll(client_id, device_code).await {
                Ok(Poll::Waiting) | Err(TraktError::Unavailable(_) | TraktError::SlowDown(_)) => {}
                Ok(Poll::SlowDown) => interval += Duration::from_secs(5),
                Ok(Poll::Approved(tokens)) => break tokens,
                Ok(Poll::Denied) => return Err("The request was declined on Trakt’s site.".to_string()),
                Ok(Poll::Expired) => return Err("The code has expired. Start again to get a new one.".to_string()),
                Err(TraktError::PlanLimit) => return Err(PLAN_LIMIT.to_string()),
                Err(_) => return Err(APP_REFUSED.to_string()),
            }
        };
        let settings = self
            .client
            .get::<UserSettings>(client_id, &tokens.access, "/users/settings")
            .await;
        let username = match settings {
            Ok(settings) => settings.user.username,
            Err(error) => {
                let _ = self.client.revoke(client_id, &tokens.access).await;
                return Err(match error {
                    TraktError::PlanLimit => PLAN_LIMIT,
                    TraktError::AppRefused => APP_REFUSED,
                    _ => "Trakt approved the code but didn’t say whose account it is. Try again.",
                }
                .to_string());
            }
        };
        // Cancelled, or the Client ID changed, while Trakt was answering.
        if !self.is_current(user_id, attempt) {
            let _ = self.client.revoke(client_id, &tokens.access).await;
            return Ok(());
        }
        self.store.save_link(user_id, &username, &tokens).map_err(|error| {
            tracing::warn!(%error, "could not save a Trakt link");
            "VOLT couldn’t save the link. Try again.".to_string()
        })
    }

    pub fn cancel_link(&self, user_id: UserId) -> Result<TraktStatus> {
        self.links.lock().remove(&user_id);
        self.status(user_id)
    }

    pub fn set_options(&self, user_id: UserId, options: TraktOptions) -> Result<TraktStatus> {
        if !self.store.set_options(user_id, options)? {
            bail!("Connect your Trakt account first.");
        }
        self.sync_wanted.notify_one();
        self.status(user_id)
    }

    pub fn sync_now(&self, user_id: UserId) -> Result<TraktStatus> {
        if !self.store.sync_soon(user_id)? {
            bail!("Connect your Trakt account first.");
        }
        self.sync_wanted.notify_one();
        self.jobs_waiting.notify_one();
        self.status(user_id)
    }

    /// Forgets the account here first. Telling Trakt is a courtesy that may fail.
    pub async fn unlink(&self, user_id: UserId) -> Result<TraktStatus> {
        self.links.lock().remove(&user_id);
        let credentials = self.store.credentials(user_id)?;
        self.store.unlink(user_id)?;
        if let (Some(credentials), Some(client_id)) = (credentials, self.client_id()?) {
            if let Err(error) = self.client.revoke(&client_id, &credentials.tokens.access).await {
                tracing::debug!(?error, "Trakt was not told about an unlinked account");
            }
        }
        self.status(user_id)
    }

    pub(in crate::integrations) fn wake(&self) {
        self.jobs_waiting.notify_one();
    }

    pub(in crate::integrations) fn spawn(&self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            tokio::join!(
                repeat(shutdown.clone(), &service.jobs_waiting, || service.send_jobs()),
                repeat(shutdown, &service.sync_wanted, || service.sync_everyone()),
            );
        })
    }

    /// One job per person per round, so nobody waits for somebody else's long queue.
    async fn send_jobs(&self) -> Result<()> {
        self.store.drop_old_jobs()?;
        if self.client_id()?.is_none() {
            return Ok(());
        }
        loop {
            let people = self.store.people_with_jobs()?;
            if people.is_empty() {
                return Ok(());
            }
            let mut sent = false;
            for user_id in people {
                sent |= self.send_next_job(user_id).await?;
            }
            if sent {
                tokio::time::sleep(BETWEEN_CHANGES).await;
            }
        }
    }

    /// Returns whether a request was made.
    async fn send_next_job(&self, user_id: UserId) -> Result<bool> {
        let Some(queued) = self.store.next_job(user_id)? else {
            return Ok(false);
        };
        let Some(request) = queued.job.request(queued.created_at_ms, now_ms()) else {
            self.store.finish_job(&queued.id)?;
            return Ok(false);
        };
        match self.post(user_id, request).await {
            Ok(()) => {
                self.store.finish_job(&queued.id)?;
                self.store.record_success(user_id)?;
            }
            Err(TraktError::Rejected(status)) => {
                tracing::info!(%status, job = queued.job.kind(), "Trakt didn't accept an update");
                self.store.finish_job(&queued.id)?;
            }
            Err(error) => self.leave_alone_for_a_while(user_id, &error)?,
        }
        Ok(true)
    }

    fn leave_alone_for_a_while(&self, user_id: UserId, error: &TraktError) -> Result<()> {
        let hour = Duration::from_secs(60 * 60);
        let (wait, message) = match error {
            // Already marked as needing a new link.
            TraktError::SignInExpired => return Ok(()),
            TraktError::AppRefused => (hour, APP_REFUSED),
            TraktError::PlanLimit => (hour * 6, PLAN_LIMIT),
            TraktError::SlowDown(wait) => ((*wait).max(Duration::from_secs(1)), UNREACHABLE),
            TraktError::Rejected(_) | TraktError::Unavailable(_) => {
                let failures = self.store.credentials(user_id)?.map_or(0, |found| found.failures);
                let minutes = 1_u64 << failures.clamp(0, 6);
                (Duration::from_secs(60 * minutes).min(hour), UNREACHABLE)
            }
        };
        tracing::info!(?error, wait_seconds = wait.as_secs(), "Trakt update postponed");
        self.store.record_failure(user_id, now_ms() + i64::try_from(wait.as_millis())?, message)
    }

    async fn sync_everyone(&self) -> Result<()> {
        if self.client_id()?.is_none() {
            return Ok(());
        }
        for user_id in self.store.people_to_sync()? {
            match self.sync(user_id).await {
                Ok(()) => self.store.record_success(user_id)?,
                Err(SyncError::Trakt(error)) => self.leave_alone_for_a_while(user_id, &error)?,
                Err(SyncError::Local(error)) => {
                    tracing::warn!(error = format!("{error:#}"), "could not sync with Trakt");
                    let error = TraktError::Unavailable("the sync failed on this server".to_string());
                    self.leave_alone_for_a_while(user_id, &error)?;
                }
            }
        }
        Ok(())
    }

    async fn sync(&self, user_id: UserId) -> Result<(), SyncError> {
        let marker = self.get::<LastActivities>(user_id, "/sync/last_activities").await?.marker();
        let next = now_ms() + SYNC_EVERY_MS;
        if self.store.activity_marker(user_id)?.as_deref() == Some(&marker) {
            self.store.finish_sync(user_id, next, &marker)?;
            return Ok(());
        }
        let movies = self.get::<Vec<WatchedMovie>>(user_id, "/sync/watched/movies").await?;
        let shows = self.get::<Vec<WatchedShow>>(user_id, "/sync/watched/shows").await?;
        let on_trakt = sync::match_watched(&self.store, &movies, &shows)?;
        let plan = sync::plan(&on_trakt, &self.store.local_marks(user_id)?, now_ms());

        self.store.agree(user_id, plan.agree)?;
        for event in sync::import(&self.store, &self.personalization, user_id, &plan.import)? {
            self.event_bus.publish_committed(event)?;
        }
        for batch in plan.send.chunks(SEND_BATCH) {
            let titles = sync::sendable(&self.store, batch)?;
            let entries: Vec<_> = titles.iter().map(|(title, at)| (title, Some(*at))).collect();
            let Some(request) = history("/sync/history", &entries) else { continue };
            self.post(user_id, request).await?;
            self.store.agree(
                user_id,
                titles.iter().map(|(title, at)| ((title.kind.clone(), title.id.clone()), *at)).collect(),
            )?;
            tokio::time::sleep(BETWEEN_CHANGES).await;
        }
        let marker = if plan.unsettled { "" } else { &marker };
        self.store.finish_sync(user_id, next, marker)?;
        Ok(())
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, user_id: UserId, path: &str) -> TraktResult<T> {
        self.authorized(user_id, |client_id, token| async move {
            self.client.get(&client_id, &token, path).await
        })
        .await
    }

    async fn post(&self, user_id: UserId, request: Request) -> TraktResult<()> {
        let request = &request;
        self.authorized(user_id, |client_id, token| async move {
            self.client.post(&client_id, &token, request.path, &request.body).await
        })
        .await
    }

    /// Runs a request with a valid token, renewing it once if Trakt says it isn't.
    async fn authorized<T, F, Fut>(&self, user_id: UserId, send: F) -> TraktResult<T>
    where
        F: Fn(String, String) -> Fut,
        Fut: Future<Output = TraktResult<T>>,
    {
        let client_id = self
            .client_id()
            .map_err(local)?
            .ok_or(TraktError::AppRefused)?;
        let token = self.token(user_id, &client_id, None).await?;
        match send(client_id.clone(), token.clone()).await {
            Err(TraktError::SignInExpired) => {}
            result => return result,
        }
        let token = self.token(user_id, &client_id, Some(&token)).await?;
        let result = send(client_id, token).await;
        if matches!(result, Err(TraktError::SignInExpired)) {
            self.store.require_relink(user_id).map_err(local)?;
        }
        result
    }

    /// `refused` is a token that Trakt just turned down.
    async fn token(&self, user_id: UserId, client_id: &str, refused: Option<&str>) -> TraktResult<String> {
        let _guard = self.renewing.lock().await;
        let current = self
            .store
            .credentials(user_id)
            .map_err(local)?
            .ok_or(TraktError::SignInExpired)?
            .tokens;
        let must_renew = refused == Some(current.access.as_str()) || current.expires_at_ms <= now_ms();
        if !must_renew && current.expires_at_ms - RENEW_BEFORE_MS > now_ms() {
            return Ok(current.access);
        }
        match self.client.refresh(client_id, &current.refresh).await {
            Ok(tokens) => {
                let Tokens { access, .. } = &tokens;
                let access = access.clone();
                self.store.save_tokens(user_id, &tokens).map_err(local)?;
                Ok(access)
            }
            Err(TraktError::SignInExpired) => {
                self.store.require_relink(user_id).map_err(local)?;
                Err(TraktError::SignInExpired)
            }
            Err(_) if !must_renew => Ok(current.access),
            Err(error) => Err(error),
        }
    }
}

fn local(error: anyhow::Error) -> TraktError {
    TraktError::Unavailable(format!("{error:#}"))
}

enum SyncError {
    Trakt(TraktError),
    Local(anyhow::Error),
}

impl From<TraktError> for SyncError {
    fn from(error: TraktError) -> Self {
        Self::Trakt(error)
    }
}

impl From<anyhow::Error> for SyncError {
    fn from(error: anyhow::Error) -> Self {
        Self::Local(error)
    }
}

/// Runs `work` when woken and every so often, until the server stops.
async fn repeat<F, Fut>(mut shutdown: watch::Receiver<bool>, wake: &Notify, work: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    while !*shutdown.borrow() {
        tokio::select! {
            result = work() => if let Err(error) = result {
                tracing::warn!(error = format!("{error:#}"), "Trakt work failed");
            },
            changed = shutdown.changed() => {
                if changed.is_err() { return }
                continue;
            }
        }
        tokio::select! {
            _ = wake.notified() => {}
            _ = tokio::time::sleep(CHECK_INTERVAL) => {}
            changed = shutdown.changed() => if changed.is_err() { return },
        }
    }
}
