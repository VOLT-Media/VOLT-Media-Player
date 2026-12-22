use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::json;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::server_events::RequestedTitle;

use super::downloader::{Failure, Service, known_monitor, tidy_address, tidy_key};
use super::store::{Found, NewRequest, Outgoing, RequestStore, SendResult};
use super::{
    LinkedService, MAX_REASON_LENGTH, RequestKind, RequestState, SendState, ServiceCheck,
    ServiceInput, TitleRequest,
};
use crate::authz::model::ActorContext;
use crate::configuration::service::ConfigurationService;
use crate::event_bus::EventBus;
use crate::identity::service::IdentityService;
use crate::metadata::model::TitleRef;
use crate::notifications::service::NotificationService;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::rate_limit::RateLimiter;
use crate::server_events::spawn_loop;

const SETTINGS: &str = "title_requests";
const ARRIVAL_INTERVAL: Duration = Duration::from_secs(20);
const SEND_INTERVAL: Duration = Duration::from_secs(10);
/// How long to wait after each failed attempt. The last failure is final.
const RETRY_AFTER: [Duration; 6] = [
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
    Duration::from_secs(3 * 60 * 60),
    Duration::from_secs(6 * 60 * 60),
];
const SEARCHES_PER_MINUTE: u32 = 40;

/// What [`RequestService::ask`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub id: String,
    pub state: RequestState,
}

#[derive(Clone)]
pub struct RequestService {
    store: RequestStore,
    identity: IdentityService,
    notifications: NotificationService,
    configuration: ConfigurationService,
    event_bus: Arc<EventBus>,
    own_port: Arc<AtomicU16>,
    wake: Arc<Notify>,
    searches: Arc<RateLimiter>,
}

impl std::fmt::Debug for RequestService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RequestService")
            .finish_non_exhaustive()
    }
}

fn now_ms() -> i64 {
    i64::try_from(TimestampMs::now().0).unwrap_or(i64::MAX)
}

impl RequestService {
    pub fn new(
        datastore: StoreDatastore,
        identity: IdentityService,
        notifications: NotificationService,
        configuration: ConfigurationService,
        event_bus: Arc<EventBus>,
        own_port: u16,
    ) -> Self {
        Self {
            store: RequestStore::new(datastore),
            identity,
            notifications,
            configuration,
            event_bus,
            own_port: Arc::new(AtomicU16::new(own_port)),
            wake: Arc::default(),
            searches: Arc::new(RateLimiter::new(
                SEARCHES_PER_MINUTE,
                Duration::from_secs(60),
            )),
        }
    }

    pub(crate) fn set_own_port(&self, port: u16) {
        self.own_port.store(port, Ordering::Relaxed);
    }

    fn port(&self) -> u16 {
        self.own_port.load(Ordering::Relaxed)
    }

    fn publish(&self, event: Option<EventEnvelope>) -> Result<()> {
        match event {
            Some(event) => self
                .event_bus
                .publish_committed(event)
                .map(drop)
                .map_err(|error| anyhow!(error.to_string())),
            None => Ok(()),
        }
    }

    /// Whether people may ask. On until the owner turns it off.
    pub fn accepting(&self) -> Result<bool> {
        Ok(self
            .configuration
            .override_value(SETTINGS)?
            .and_then(|settings| settings.get("accepting")?.as_bool())
            .unwrap_or(true))
    }

    pub fn set_accepting(&self, accepting: bool) -> Result<()> {
        self.configuration
            .save_override(SETTINGS, json!({ "accepting": accepting }))
            .map(drop)
    }

    /// Fails when one person searches so often that it slows everybody's metadata down.
    pub(crate) fn count_search(&self, user: &str) -> Result<()> {
        if !self.searches.allow(user) {
            bail!("That was a lot of searches. Wait a minute and try again.");
        }
        Ok(())
    }

    pub(crate) fn asked_by(
        &self,
        user: &str,
        kind: RequestKind,
    ) -> Result<BTreeMap<TitleRef, (String, RequestState)>> {
        self.store.asked_by(user, kind)
    }

    pub(crate) fn in_libraries(
        &self,
        kind: RequestKind,
        references: &[TitleRef],
    ) -> Result<Vec<(TitleRef, String)>> {
        self.store.in_libraries(kind, references)
    }

    /// What one person asked for, or everything.
    pub(crate) fn list(&self, user: Option<&str>) -> Result<Vec<TitleRequest>> {
        self.check_arrivals()?;
        let hidden: BTreeSet<_> = self
            .store
            .found()?
            .into_iter()
            .map(|found| (found.request_id, found.user_id))
            .collect();
        let mut requests = self.store.list(user)?;
        for request in &mut requests {
            for person in &mut request.people {
                person.cannot_see_it =
                    hidden.contains(&(request.id.clone(), person.user_id.clone()));
            }
        }
        Ok(requests)
    }

    pub(crate) fn ask(&self, wanted: NewRequest, in_library: bool) -> Result<Asked> {
        let (id, state, event) = self.store.ask(wanted, in_library, now_ms())?;
        self.publish(event)?;
        Ok(Asked { id, state })
    }

    pub(crate) fn withdraw(&self, id: &str, user: &str) -> Result<()> {
        self.publish(self.store.withdraw(id, user)?)
    }

    pub(crate) fn remove(&self, id: &str) -> Result<RequestedTitle> {
        let (request, event) = self.store.remove(id)?;
        self.publish(Some(event))?;
        Ok(request)
    }

    /// `send` passes it on as well, when a service for it is linked.
    pub(crate) fn approve(&self, id: &str, send: bool) -> Result<RequestedTitle> {
        let kind = self.kind_of(id)?;
        let send = send && self.store.service(kind)?.is_some();
        let (request, event) = self.store.decide(id, true, None, send, now_ms())?;
        self.publish(Some(event))?;
        self.wake.notify_one();
        Ok(request)
    }

    pub(crate) fn decline(&self, id: &str, reason: Option<String>) -> Result<RequestedTitle> {
        let reason = reason
            .map(|reason| reason.trim().to_string())
            .filter(|reason| !reason.is_empty());
        if reason
            .as_ref()
            .is_some_and(|reason| reason.chars().count() > MAX_REASON_LENGTH)
        {
            bail!("Use at most {MAX_REASON_LENGTH} characters for the reason.");
        }
        let (request, event) = self.store.decide(id, false, reason, false, now_ms())?;
        self.publish(Some(event))?;
        Ok(request)
    }

    pub(crate) fn send_again(&self, id: &str) -> Result<RequestedTitle> {
        let kind = self.kind_of(id)?;
        if self.store.service(kind)?.is_none() {
            bail!("Link {} first.", kind.service_name());
        }
        let request = self.store.send_again(id, now_ms())?;
        self.wake.notify_one();
        Ok(request)
    }

    /// For a title VOLT couldn't recognise when it arrived.
    pub(crate) fn mark_arrived(&self, id: &str) -> Result<RequestedTitle> {
        let waiting = self.store.people_waiting(id)?.into_iter().collect();
        let Some((request, event)) = self.store.arrived(id, waiting, None, None, now_ms())? else {
            bail!("Everybody who asked for it has already been told.");
        };
        self.publish(Some(event))?;
        Ok(request)
    }

    fn kind_of(&self, id: &str) -> Result<RequestKind> {
        self.store
            .list(None)?
            .into_iter()
            .find(|request| request.id == id)
            .map(|request| request.kind)
            .ok_or_else(|| anyhow!("That request no longer exists."))
    }

    pub fn services(&self) -> Result<Vec<LinkedService>> {
        Ok(self
            .store
            .services()?
            .into_iter()
            .map(|service| service.link)
            .collect())
    }

    fn entered(&self, input: &ServiceInput) -> Result<Service> {
        let url = tidy_address(&input.url)?;
        let api_key = match input
            .api_key
            .as_deref()
            .filter(|key| !key.trim().is_empty())
        {
            Some(key) => tidy_key(key)?,
            None => {
                // A saved key only ever goes where it was meant to go.
                let saved = self
                    .store
                    .service(input.kind)?
                    .filter(|saved| saved.link.url == url);
                match saved {
                    Some(saved) => saved.api_key,
                    None => tidy_key("")?,
                }
            }
        };
        Ok(Service {
            api_key,
            link: LinkedService {
                kind: input.kind,
                url,
                allow_home_network: input.allow_home_network,
                quality_profile_id: input.quality_profile_id.unwrap_or_default(),
                root_folder: input.root_folder.clone().unwrap_or_default(),
                monitor: known_monitor(input.kind, input.monitor.as_deref())?,
                search_now: input.search_now,
            },
        })
    }

    /// Connects without saving anything, and lists what can be chosen.
    pub async fn check_service(&self, input: &ServiceInput) -> Result<ServiceCheck> {
        self.entered(input)?
            .check(self.port())
            .await
            .map_err(|failure| anyhow!(failure.message()))
    }

    pub async fn save_service(&self, input: &ServiceInput) -> Result<()> {
        let service = self.entered(input)?;
        let offered = service
            .check(self.port())
            .await
            .map_err(|failure| anyhow!(failure.message()))?;
        let link = &service.link;
        if !offered
            .quality_profiles
            .iter()
            .any(|profile| profile.id == link.quality_profile_id)
        {
            bail!("Choose a quality profile.");
        }
        if !offered
            .root_folders
            .iter()
            .any(|folder| folder.path == link.root_folder)
        {
            bail!("Choose a folder.");
        }
        self.store.save_service(service, now_ms())
    }

    pub fn remove_service(&self, kind: RequestKind) -> Result<()> {
        self.store.remove_service(kind)
    }

    pub fn spawn(&self, shutdown: watch::Receiver<bool>) -> Vec<JoinHandle<()>> {
        let watcher = self.clone();
        vec![
            spawn_loop(
                ARRIVAL_INTERVAL,
                shutdown.clone(),
                "requested title check",
                move || {
                    watcher.store.remove_orphans()?;
                    watcher.check_arrivals()
                },
            ),
            self.spawn_sender(shutdown),
        ]
    }

    /// Tells the people who asked for a title once it is in a library they can see.
    pub(crate) fn check_arrivals(&self) -> Result<()> {
        let mut actors = HashMap::<String, Option<ActorContext>>::new();
        let mut arrived = BTreeMap::<(String, String), (String, Vec<String>)>::new();
        let mut told = BTreeSet::new();
        for Found {
            request_id,
            user_id,
            item_ref,
            library_id,
        } in self.store.found()?
        {
            // A title can be in two libraries; one message is enough.
            if told.contains(&(request_id.clone(), user_id.clone())) {
                continue;
            }
            let actor = match actors.get(&user_id) {
                Some(actor) => actor,
                None => {
                    let actor = self.identity.background_actor_for(user_id.parse()?)?;
                    actors.entry(user_id.clone()).or_insert(actor)
                }
            };
            let Some(actor) = actor else { continue };
            if self
                .notifications
                .may_see(actor, Some(library_id.parse()?), Some(&item_ref))?
            {
                told.insert((request_id.clone(), user_id.clone()));
                arrived
                    .entry((request_id, item_ref))
                    .or_insert_with(|| (library_id, Vec::new()))
                    .1
                    .push(user_id);
            }
        }
        for ((request, item_ref), (library, users)) in arrived {
            let told =
                self.store
                    .arrived(&request, users, Some(item_ref), Some(library), now_ms())?;
            self.publish(told.map(|(_, event)| event))?;
        }
        Ok(())
    }

    fn spawn_sender(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            while !*shutdown.borrow() {
                match service.store.due(now_ms()) {
                    Ok(due) => {
                        for outgoing in due {
                            let result = tokio::select! {
                                result = service.send(&outgoing) => result,
                                _ = shutdown.wait_for(|stop| *stop) => return,
                            };
                            let saved = service
                                .store
                                .finish_send(&outgoing, result)
                                .and_then(|event| service.publish(event));
                            if let Err(error) = saved {
                                tracing::warn!(%error, "could not save how a request was sent");
                            }
                        }
                    }
                    Err(error) => tracing::warn!(%error, "could not read the requests to send"),
                }
                tokio::select! {
                    _ = service.wake.notified() => {}
                    _ = tokio::time::sleep(SEND_INTERVAL) => {}
                    changed = shutdown.changed() => if changed.is_err() { return },
                }
            }
        })
    }

    async fn send(&self, outgoing: &Outgoing) -> SendResult {
        let name = outgoing.kind.service_name();
        let result = match self.store.service(outgoing.kind) {
            Ok(Some(service)) => service.add(self.port(), &outgoing.references).await,
            Ok(None) => Err(Failure::ForGood(format!("{name} isn’t linked any more."))),
            Err(error) => {
                tracing::warn!(%error, "could not read a linked service");
                Err(Failure::ForNow(
                    "VOLT couldn’t read its own settings.".into(),
                ))
            }
        };
        match result {
            Ok(note) => SendResult {
                state: SendState::Sent,
                note,
                next_at_ms: None,
            },
            Err(failure) => {
                let wait = match &failure {
                    Failure::ForNow(_) => usize::try_from(outgoing.attempts)
                        .ok()
                        .and_then(|attempt| RETRY_AFTER.get(attempt)),
                    Failure::ForGood(_) => None,
                };
                SendResult {
                    state: if wait.is_some() {
                        SendState::Waiting
                    } else {
                        SendState::Failed
                    },
                    note: Some(failure.message()),
                    next_at_ms: wait.map(|wait| {
                        now_ms().saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
                    }),
                }
            }
        }
    }
}
