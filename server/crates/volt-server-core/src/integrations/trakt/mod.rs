//! Trakt: keeps a person's viewing history on trakt.tv up to date.
//!
//! The owner registers an app with Trakt and enters its Client ID once. After that
//! everybody links their own account by typing a short code on Trakt's site; VOLT never
//! sees a Trakt password. Only titles that are matched to a film or TV database are
//! ever sent, so home videos and unmatched files stay private.

mod client;
mod messages;
mod service;
mod store;
mod sync;

use serde::Serialize;

pub use service::TraktService;
pub(super) use store::{on_item_tx, on_playback_tx};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraktOptions {
    /// Tell Trakt what is playing and what was finished.
    pub scrobble: bool,
    /// Keep watched marks the same in both places.
    pub sync_watched: bool,
    /// Also delete a title's Trakt history when it is marked unwatched in VOLT.
    pub remove_unwatched: bool,
    pub sync_ratings: bool,
}

impl Default for TraktOptions {
    fn default() -> Self {
        Self { scrobble: true, sync_watched: true, remove_unwatched: false, sync_ratings: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraktServerSettings {
    pub client_id: Option<String>,
    /// The Client ID comes with this build or its environment, so nothing has to be entered.
    pub provided: bool,
    pub linked_accounts: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraktAccount {
    pub username: String,
    pub needs_relink: bool,
    pub scrobble: bool,
    pub sync_watched: bool,
    pub remove_unwatched: bool,
    pub sync_ratings: bool,
    pub last_error: Option<String>,
    pub last_synced_at_ms: Option<i64>,
    pub waiting: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum TraktLink {
    #[serde(rename_all = "camelCase")]
    Waiting { user_code: String, verification_url: String, expires_at_ms: i64 },
    #[serde(rename_all = "camelCase")]
    Failed { message: String },
}

/// Everything the Trakt part of a person's settings shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraktStatus {
    pub available: bool,
    pub account: Option<TraktAccount>,
    pub link: Option<TraktLink>,
}
