use anyhow::{Context, Result, anyhow};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::App;
use crate::authz::model::ActorContext;
use crate::library::repository::LibraryRepository;
use crate::metadata::model::TitleKind;
use crate::notifications::model::{
    DeviceOwner, Notification, NotificationPreferences, SeriesAlerts, WebPushSubscription,
};
use crate::notifications::service::AppFeed;
use crate::player::service::VisiblePlayerRoots;
use crate::server_events::OpenProblem;

/// Everything the notifications page and its settings show.
#[derive(Debug, Clone)]
pub struct NotificationInbox {
    pub notifications: Vec<InboxEntry>,
    pub preferences: NotificationPreferences,
    /// Only people who can see how the server is doing hear about its problems.
    pub hears_server_problems: bool,
    /// Whether a plugin here can send this person messages.
    pub hears_plugins: bool,
    pub push_public_key: String,
    pub browser_registered: bool,
    pub app_registered: bool,
}

#[derive(Debug, Clone)]
pub struct InboxEntry {
    pub notification: Notification,
    pub poster_url: Option<String>,
}

impl App {
    pub(super) fn spawn_server_events(
        &self,
        shutdown: watch::Receiver<bool>,
    ) -> Vec<JoinHandle<()>> {
        let config = self.config.clone();
        let backups = self.backups.clone();
        let configuration = self.configuration.clone();
        let storage = move || {
            let mut folders = vec![
                config.database_path.clone(),
                config.playback_hls_root_dir.clone(),
                config.trickplay_artifacts_dir.clone(),
            ];
            folders.extend(backups.directory().ok());
            folders.extend(
                crate::live_tv::dvr::recording_directory(&configuration)
                    .ok()
                    .flatten(),
            );
            folders
        };
        self.server_events.spawn(storage, shutdown)
    }

    pub fn notification_inbox(&self, actor: &ActorContext) -> Result<NotificationInbox> {
        let owner = self.device_owner(actor)?;
        let notifications = self
            .notifications
            .list(actor, owner.user_id)?
            .into_iter()
            .map(|notification| {
                Ok(InboxEntry {
                    poster_url: self.notification_poster(&notification)?,
                    notification,
                })
            })
            .collect::<Result<_>>()?;
        Ok(NotificationInbox {
            notifications,
            preferences: self.notifications.preferences(owner.user_id)?,
            hears_server_problems: self.authz.can_read_operations(actor).is_ok(),
            hears_plugins: self.plugin_runtime.sends_messages(),
            push_public_key: self.notifications.push_public_key(),
            browser_registered: self.notifications.browser_registered(owner.session_id)?,
            app_registered: self.notifications.app_registered(owner.session_id)?,
        })
    }

    /// Marks one notification as read, or all of them.
    pub fn read_notifications(&self, actor: &ActorContext, id: Option<String>) -> Result<()> {
        self.notifications
            .mark_read(self.device_owner(actor)?.user_id, id)
    }

    /// Removes one notification, or all of them.
    pub fn remove_notifications(&self, actor: &ActorContext, id: Option<String>) -> Result<()> {
        self.notifications
            .remove(self.device_owner(actor)?.user_id, id)
    }

    pub fn save_notification_preferences(
        &self,
        actor: &ActorContext,
        preferences: NotificationPreferences,
    ) -> Result<()> {
        self.notifications
            .save_preferences(self.device_owner(actor)?.user_id, preferences)
    }

    /// None when `actor` can't see such a show.
    pub fn series_alerts(
        &self,
        actor: &ActorContext,
        series_id: &str,
    ) -> Result<Option<SeriesAlerts>> {
        let owner = self.device_owner(actor)?;
        if !self.is_visible_series(actor, series_id)? {
            return Ok(None);
        }
        self.notifications
            .series_alerts(owner.user_id, series_id)
            .map(Some)
    }

    /// False when `actor` can't see such a show.
    pub fn follow_series(
        &self,
        actor: &ActorContext,
        series_id: &str,
        following: bool,
    ) -> Result<bool> {
        let owner = self.device_owner(actor)?;
        if !self.is_visible_series(actor, series_id)? {
            return Ok(false);
        }
        self.notifications
            .follow_series(owner.user_id, series_id, following)?;
        Ok(true)
    }

    pub fn register_browser_alerts(
        &self,
        actor: &ActorContext,
        subscription: WebPushSubscription,
    ) -> Result<()> {
        self.notifications
            .register_browser(self.device_owner(actor)?, subscription)
    }

    pub fn remove_browser_alerts(&self, actor: &ActorContext) -> Result<()> {
        self.notifications
            .remove_browser(self.device_owner(actor)?.session_id)
    }

    /// False when this browser has to turn alerts on again.
    pub fn test_browser_alerts(&self, actor: &ActorContext) -> Result<bool> {
        self.notifications
            .test_browser(self.device_owner(actor)?.session_id)
    }

    pub fn register_app_alerts(&self, actor: &ActorContext) -> Result<String> {
        self.notifications.register_app(self.device_owner(actor)?)
    }

    pub fn remove_app_alerts(&self, actor: &ActorContext) -> Result<()> {
        self.notifications
            .remove_app(self.device_owner(actor)?.session_id)
    }

    /// New alerts for a phone app that runs in the background. The secret from
    /// [`Self::register_app_alerts`] is all it needs, and all that it opens.
    pub fn app_alert_feed(&self, secret: &str, shown: Vec<String>, away: bool) -> Result<AppFeed> {
        self.notifications.app_feed(secret, shown, away)
    }

    /// None when `actor` may not see how the server is doing.
    pub fn open_server_problems(&self, actor: &ActorContext) -> Result<Option<Vec<OpenProblem>>> {
        if self.authz.can_read_operations(actor).is_err() {
            return Ok(None);
        }
        self.server_events.open_problems().map(Some)
    }

    /// The player page of `movie:<id>`, `series:<id>` or `library:<id>`. None when
    /// `actor` can't see it.
    pub fn player_page_path(&self, actor: &ActorContext, item_ref: &str) -> Result<Option<String>> {
        self.device_owner(actor)?;
        let Some((kind, id)) = item_ref.split_once(':') else {
            return Ok(None);
        };
        let roots = self.library_roots(actor)?;
        let visible = VisiblePlayerRoots::new(&roots);
        let player = self.player_for_actor(actor)?;
        let kind = match kind {
            "movie" => TitleKind::Movie,
            "series" => TitleKind::Series,
            "library" => {
                return Ok(player
                    .libraries(visible)?
                    .into_iter()
                    .find(|library| library.id.to_string() == id)
                    .map(|library| format!("/player/{}", library.slug)));
            }
            _ => return Ok(None),
        };
        if self.visible_title(actor, id)?.is_none() {
            return Ok(None);
        }
        let links = player.title_links(visible)?;
        Ok(links(kind, id)?.map(|(library, title)| format!("/player/{library}/{title}")))
    }

    fn is_visible_series(&self, actor: &ActorContext, id: &str) -> Result<bool> {
        Ok(matches!(
            self.visible_title(actor, id)?,
            Some((TitleKind::Series, _))
        ))
    }

    fn notification_poster(&self, notification: &Notification) -> Result<Option<String>> {
        let repository = self.library.repository();
        let poster = match notification
            .item_ref
            .as_deref()
            .and_then(|item| item.split_once(':'))
        {
            Some(("movie", id)) => repository
                .get_movie(id.parse()?)?
                .and_then(|movie| movie.poster_url),
            Some(("series", id)) => repository
                .get_series(id.parse()?)?
                .and_then(|series| series.poster_url),
            _ => None,
        };
        Ok(poster.filter(|url| !url.is_empty()))
    }

    fn device_owner(&self, actor: &ActorContext) -> Result<DeviceOwner> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(DeviceOwner {
            user_id: actor.user_id().context("Sign in to see notifications.")?,
            session_id: actor
                .session_id()
                .context("Sign in to see notifications.")?,
        })
    }
}
