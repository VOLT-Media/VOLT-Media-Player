use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{LibraryId, SessionId, UserId};

use super::delivery::payload;
use super::model::{
    DeviceOwner, EpisodeAlerts, Notification, NotificationKind, NotificationPreferences,
    SeriesAlerts, WebPushSubscription,
};
use super::store::{Draft, DraftText, NotificationStore};
use super::web_push::{Message, Outcome, WebPushSender, checked_address};
use crate::AppConfig;
use crate::authz::model::ActorContext;
use crate::authz::service::AuthorizationService;
use crate::identity::service::IdentityService;
use crate::library::content_filter::ContentFilter;
use crate::library::repository::LibraryRepository;
use crate::persistence::event_store::EventLogStore;
use crate::persistence::secret_store::ServerSecretStore;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::personalization::model::{PersonalizedItemKind, PersonalizedItemRef};
use crate::server_events::spawn_loop;

const INTERVAL: Duration = Duration::from_secs(5);
const PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);
const PUSH_KEY_NAME: &str = "web_push_key";
const PER_APP_REQUEST: usize = 20;
const WEB_PUSH: &str = "web_push";
const APP: &str = "app";

/// Something a plugin has to say.
#[derive(Debug, Clone)]
pub(crate) struct PluginMessage {
    pub to: Vec<String>,
    /// A newer message with the same key replaces this one.
    pub key: String,
    pub title: String,
    pub body: String,
    pub link: String,
    /// The title whose picture to show.
    pub item: Option<String>,
}

#[derive(Clone)]
pub struct NotificationService {
    pub(super) store: NotificationStore,
    pub(super) event_log: EventLogStore,
    pub(super) identity: IdentityService,
    pub(super) authz: Arc<AuthorizationService>,
    pub(super) push: Arc<WebPushSender>,
    library: Arc<dyn LibraryRepository>,
    config: AppConfig,
}

impl std::fmt::Debug for NotificationService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NotificationService")
            .finish_non_exhaustive()
    }
}

/// What a phone app gets when it asks for new alerts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFeed {
    /// The app is signed out, or its alerts were turned off.
    Unknown,
    /// The account may only be used at home.
    AwayFromHome,
    Alerts(Vec<Notification>),
}

impl NotificationService {
    pub fn new(
        datastore: StoreDatastore,
        identity: IdentityService,
        library: Arc<dyn LibraryRepository>,
        config: AppConfig,
    ) -> Result<Self> {
        let secrets = ServerSecretStore::new(datastore.clone());
        let fresh = WebPushSender::generate_key()?;
        let key =
            wait_for_sql(async move { secrets.ensure_secret_with(PUSH_KEY_NAME, fresh).await })?;
        Ok(Self {
            store: NotificationStore::new(datastore.clone()),
            event_log: EventLogStore::new(datastore),
            identity,
            authz: Arc::new(AuthorizationService::new()?),
            push: Arc::new(WebPushSender::new(&key)?),
            library,
            config,
        })
    }

    pub fn spawn(&self, shutdown: watch::Receiver<bool>) -> Vec<JoinHandle<()>> {
        let (dispatcher, deliverer, pruner) = (self.clone(), self.clone(), self.clone());
        vec![
            spawn_loop(
                INTERVAL,
                shutdown.clone(),
                "notification dispatch",
                move || dispatcher.dispatch(TimestampMs::now().0),
            ),
            spawn_loop(
                INTERVAL,
                shutdown.clone(),
                "browser alert delivery",
                move || deliverer.deliver(TimestampMs::now().0),
            ),
            spawn_loop(
                PRUNE_INTERVAL,
                shutdown,
                "notification clean-up",
                move || pruner.store.prune(TimestampMs::now().0),
            ),
        ]
    }

    /// What `actor` has been told and may still see, newest first.
    pub(crate) fn list(&self, actor: &ActorContext, user: UserId) -> Result<Vec<Notification>> {
        self.visible(actor, self.store.list(user)?)
    }

    pub(crate) fn mark_read(&self, user: UserId, id: Option<String>) -> Result<()> {
        self.store.mark_read(user, id, TimestampMs::now().0)
    }

    pub(crate) fn remove(&self, user: UserId, id: Option<String>) -> Result<()> {
        self.store.remove(user, id)
    }

    pub(crate) fn preferences(&self, user: UserId) -> Result<NotificationPreferences> {
        self.store.preferences_for(user)
    }

    pub(crate) fn save_preferences(
        &self,
        user: UserId,
        preferences: NotificationPreferences,
    ) -> Result<()> {
        self.store
            .save_preferences(user, preferences, TimestampMs::now().0)
    }

    pub(crate) fn series_alerts(&self, user: UserId, series_id: &str) -> Result<SeriesAlerts> {
        let user_key = user.to_string();
        let choice = self
            .store
            .series_choices(series_id)?
            .get(&user_key)
            .copied();
        let following = match (self.store.preferences_for(user)?.new_episodes, choice) {
            (EpisodeAlerts::Off, _) => false,
            (_, Some(following)) => following,
            (EpisodeAlerts::All, None) => true,
            (EpisodeAlerts::Following, None) => {
                self.store.series_audience(series_id)?.contains(&user_key)
            }
        };
        Ok(SeriesAlerts {
            following,
            chosen: choice.is_some(),
        })
    }

    /// Following a show also turns episode alerts back on, or it would do nothing.
    pub(crate) fn follow_series(
        &self,
        user: UserId,
        series_id: &str,
        following: bool,
    ) -> Result<()> {
        self.store.choose_series(user, series_id, following)?;
        let preferences = self.store.preferences_for(user)?;
        if following && preferences.new_episodes == EpisodeAlerts::Off {
            self.save_preferences(
                user,
                NotificationPreferences {
                    new_episodes: EpisodeAlerts::Following,
                    ..preferences
                },
            )?;
        }
        Ok(())
    }

    pub fn push_public_key(&self) -> String {
        self.push.public_key()
    }

    pub(crate) fn browser_registered(&self, session: SessionId) -> Result<bool> {
        self.store.has_endpoint(session, WEB_PUSH)
    }

    pub(crate) fn app_registered(&self, session: SessionId) -> Result<bool> {
        self.store.has_endpoint(session, APP)
    }

    pub(crate) fn register_browser(
        &self,
        owner: DeviceOwner,
        subscription: WebPushSubscription,
    ) -> Result<()> {
        let address = checked_address(subscription)?;
        self.store.save_endpoint(
            owner,
            WEB_PUSH,
            address.url,
            Some((address.p256dh, address.auth)),
            TimestampMs::now().0,
        )
    }

    pub(crate) fn remove_browser(&self, session: SessionId) -> Result<()> {
        self.store.remove_session_endpoints(session, WEB_PUSH)
    }

    /// Sends a message to the browser signed in with `session` right away. False when it
    /// has to turn alerts on again.
    pub(crate) fn test_browser(&self, session: SessionId) -> Result<bool> {
        let Some((endpoint_id, address)) = self.store.browser(session)? else {
            return Ok(false);
        };
        let example = Notification {
            id: String::new(),
            kind: NotificationKind::NewEpisodes,
            group: "test".to_string(),
            title: "Notifications are working".to_string(),
            body: "VOLT will tell you about new episodes and recordings here.".to_string(),
            link: "/player/notifications".to_string(),
            library_id: None,
            item_ref: None,
            updated_at_ms: 0,
            read: false,
        };
        let message = Message {
            payload: &payload(&example),
            topic: &example.group,
            lifetime: Duration::from_secs(60),
        };
        match self.push.send(&address, &message) {
            Outcome::Delivered => Ok(true),
            Outcome::Gone => {
                self.store.remove_endpoint(&endpoint_id)?;
                Ok(false)
            }
            Outcome::Refused(reason) | Outcome::Later { reason, .. } => {
                Err(anyhow::anyhow!(reason).context("send a test alert"))
            }
        }
    }

    /// A secret that lets a phone app collect this account's alerts, and nothing else.
    pub(crate) fn register_app(&self, owner: DeviceOwner) -> Result<String> {
        let mut secret = [0; 32];
        aws_lc_rs::rand::fill(&mut secret)
            .ok()
            .context("create a key for the app")?;
        let secret = URL_SAFE_NO_PAD.encode(secret);
        self.store
            .save_endpoint(owner, APP, hashed(&secret), None, TimestampMs::now().0)?;
        Ok(secret)
    }

    pub(crate) fn remove_app(&self, session: SessionId) -> Result<()> {
        self.store.remove_session_endpoints(session, APP)
    }

    /// The alerts an app has not shown yet. `shown` are the ones it has.
    pub fn app_feed(&self, secret: &str, shown: Vec<String>, away: bool) -> Result<AppFeed> {
        let Some((endpoint_id, user, remote_allowed)) = self.store.app_owner(&hashed(secret))?
        else {
            return Ok(AppFeed::Unknown);
        };
        if away && !remote_allowed {
            return Ok(AppFeed::AwayFromHome);
        }
        let Some(actor) = self.identity.background_actor_for(user)? else {
            return Ok(AppFeed::Unknown);
        };
        let alerts = self.store.collect_for_app(
            endpoint_id,
            shown,
            PER_APP_REQUEST,
            TimestampMs::now().0,
        )?;
        Ok(AppFeed::Alerts(self.visible(&actor, alerts)?))
    }

    fn visible(
        &self,
        actor: &ActorContext,
        mut notifications: Vec<Notification>,
    ) -> Result<Vec<Notification>> {
        let operations = self.authz.can_read_operations(actor).is_ok();
        let mut failure = None;
        notifications.retain(|notification| {
            if notification.kind == NotificationKind::ServerProblem {
                return operations;
            }
            self.may_see(
                actor,
                notification.library_id,
                notification.item_ref.as_deref(),
            )
            .unwrap_or_else(|error| {
                failure = Some(error);
                false
            })
        });
        failure.map_or(Ok(notifications), Err)
    }

    /// Passes a plugin's message on to the people who want to hear from plugins.
    pub(crate) fn send_from_plugin(&self, plugin: &str, message: PluginMessage) -> Result<()> {
        let now_ms = TimestampMs::now().0;
        let mut drafts = Vec::new();
        for user in &message.to {
            let user: UserId = user.parse()?;
            if self.identity.find_user(user)?.is_none() || !self.preferences(user)?.plugins {
                continue;
            }
            drafts.push(Draft {
                user_id: user,
                kind: NotificationKind::Plugin,
                group_key: plugin_group(plugin, &message.key),
                text: DraftText::Fixed {
                    title: message.title.clone(),
                    body: message.body.clone(),
                    link: message.link.clone(),
                    item: message.item.clone(),
                },
                library_id: None,
            });
        }
        self.store.save(drafts, None, now_ms)
    }

    pub(crate) fn settle_plugin_message(&self, plugin: &str, key: &str) -> Result<()> {
        self.store.settle(plugin_group(plugin, key), None, TimestampMs::now().0)
    }

    pub(crate) fn forget_plugin(&self, plugin: &str) -> Result<()> {
        self.store.remove_plugin(plugin)
    }

    /// Whether `actor` may know about a title: it is in one of their libraries and their
    /// viewing rule allows it.
    pub(crate) fn may_see(
        &self,
        actor: &ActorContext,
        library: Option<LibraryId>,
        item_ref: Option<&str>,
    ) -> Result<bool> {
        if library.is_some_and(|library| self.authz.can_browse_library(actor, library).is_err()) {
            return Ok(false);
        }
        let (Some(user), Some(item)) = (
            actor.user_id(),
            item_ref.and_then(PersonalizedItemRef::parse),
        ) else {
            return Ok(true);
        };
        let rule = self.identity.profile_settings(user)?.rule;
        if rule.unrestricted() {
            return Ok(true);
        }
        let poster = match item.kind {
            PersonalizedItemKind::Movie => self
                .library
                .get_movie(item.item_id.parse()?)?
                .and_then(|movie| movie.poster_url),
            PersonalizedItemKind::Series => self
                .library
                .get_series(item.item_id.parse()?)?
                .and_then(|series| series.poster_url),
            PersonalizedItemKind::Episode => return Ok(false),
        };
        Ok(ContentFilter::new(rule, &self.config).allows(poster.as_deref()))
    }
}

fn plugin_group(plugin: &str, key: &str) -> String {
    format!("plugin:{plugin}:{key}")
}

fn hashed(secret: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}
