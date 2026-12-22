use serde::{Deserialize, Serialize};
use volt_model::identity::ids::{LibraryId, SessionId, UserId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    NewEpisodes,
    NewMovies,
    Recording,
    ServerProblem,
    Request,
}

impl NotificationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NewEpisodes => "new_episodes",
            Self::NewMovies => "new_movies",
            Self::Recording => "recording",
            Self::ServerProblem => "server_problem",
            Self::Request => "request",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        [
            Self::NewEpisodes,
            Self::NewMovies,
            Self::Recording,
            Self::ServerProblem,
            Self::Request,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == value)
    }
}

/// Which shows a person hears about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeAlerts {
    Off,
    /// Shows they follow, have on their list or have watched.
    Following,
    All,
}

impl EpisodeAlerts {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Following => "following",
            Self::All => "all",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        [Self::Off, Self::Following, Self::All]
            .into_iter()
            .find(|alerts| alerts.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationPreferences {
    pub new_episodes: EpisodeAlerts,
    pub new_movies: bool,
    pub recordings: bool,
    pub server_problems: bool,
    /// Their own requests, and for the owner everybody's.
    #[serde(default = "on")]
    pub requests: bool,
}

fn on() -> bool {
    true
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            new_episodes: EpisodeAlerts::Following,
            new_movies: false,
            recordings: true,
            server_problems: true,
            requests: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: String,
    pub kind: NotificationKind,
    /// Shared by notifications that replace each other, such as two about one show.
    pub group: String,
    pub title: String,
    pub body: String,
    /// A page of the web player or the admin site.
    pub link: String,
    pub(crate) library_id: Option<LibraryId>,
    /// `series:<id>` or `movie:<id>`, for its picture.
    pub item_ref: Option<String>,
    pub updated_at_ms: u64,
    pub read: bool,
}

/// Whether someone hears about one show, and whether that is their own choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesAlerts {
    pub following: bool,
    pub chosen: bool,
}

/// A browser's push subscription, as its Push API describes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WebPushSubscription {
    pub endpoint: String,
    pub keys: WebPushKeys,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WebPushKeys {
    pub p256dh: String,
    pub auth: String,
}

/// The sign-in a browser's or app's alerts belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceOwner {
    pub user_id: UserId,
    pub session_id: SessionId,
}
