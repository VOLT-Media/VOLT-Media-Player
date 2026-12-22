//! Durable events about the server itself, for everything that tells people or other
//! systems what happened: notifications, webhooks and similar. They are kept in the
//! event log, so a reader that saves its own position misses nothing.

use serde::{Deserialize, Serialize};

pub const LIBRARY_TITLES_ADDED_TOPIC: &str = "library.titles_added";
pub const RECORDING_COMPLETED_TOPIC: &str = "live_tv.recording_completed";
pub const RECORDING_FAILED_TOPIC: &str = "live_tv.recording_failed";
pub const SERVER_PROBLEM_RAISED_TOPIC: &str = "server.problem_raised";
pub const SERVER_PROBLEM_CLEARED_TOPIC: &str = "server.problem_cleared";
pub const TITLE_REQUESTED_TOPIC: &str = "requests.created";
pub const TITLE_REQUEST_WITHDRAWN_TOPIC: &str = "requests.withdrawn";
pub const TITLE_REQUEST_DECIDED_TOPIC: &str = "requests.decided";
pub const TITLE_REQUEST_SEND_FAILED_TOPIC: &str = "requests.send_failed";
pub const TITLE_REQUEST_ARRIVED_TOPIC: &str = "requests.arrived";

/// The most titles one `LibraryTitlesAdded` lists. `total_count` has the real number.
pub const MAX_TITLES_PER_EVENT: usize = 100;

/// New titles in one library, sent once a batch of files has been matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryTitlesAdded {
    pub library_root_id: String,
    /// The library's first import, when everything in it is new.
    pub first_import: bool,
    pub total_count: u64,
    /// Finds every title of the batch in `title_announcements`.
    pub batch_id: String,
    pub items: Vec<AddedTitle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddedTitleKind {
    Movie,
    Episode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedTitle {
    pub item_kind: AddedTitleKind,
    pub item_id: String,
    pub title: String,
    pub year: Option<i32>,
    pub series_id: Option<String>,
    pub series_title: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
}

/// Sent as `RECORDING_COMPLETED_TOPIC` or `RECORDING_FAILED_TOPIC`. A recording the
/// server interrupted counts as failed; one that a person cancelled sends nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingFinished {
    pub recording_id: String,
    pub owner_user_id: String,
    pub title: String,
    pub channel_name: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerProblemCode {
    LowDisk,
    LibraryUnavailable,
    JobFailed,
    BackupFailed,
}

impl ServerProblemCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LowDisk => "low_disk",
            Self::LibraryUnavailable => "library_unavailable",
            Self::JobFailed => "job_failed",
            Self::BackupFailed => "backup_failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::LowDisk,
            Self::LibraryUnavailable,
            Self::JobFailed,
            Self::BackupFailed,
        ]
        .into_iter()
        .find(|code| code.as_str() == value)
    }
}

/// Sent when a problem starts and, unchanged, when it has gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProblem {
    pub code: ServerProblemCode,
    /// Tells two problems with the same code apart, such as two libraries.
    pub key: String,
    pub title: String,
    pub message: String,
}

/// A movie or show that is not in a library yet, or was not when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestedTitle {
    pub request_id: String,
    pub title: String,
    pub year: Option<i32>,
}

/// Somebody asked the owner for a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRequested {
    pub request: RequestedTitle,
    pub user_id: String,
}

/// Nobody wants the title any more, or the owner removed the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRequestWithdrawn {
    pub request: RequestedTitle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRequestDecided {
    pub request: RequestedTitle,
    pub approved: bool,
    pub reason: Option<String>,
    /// Everybody who asked for it.
    pub user_ids: Vec<String>,
}

/// An approved request could not be passed on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRequestSendFailed {
    pub request: RequestedTitle,
    /// `Radarr` or `Sonarr`.
    pub service: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRequestArrived {
    pub request: RequestedTitle,
    /// `movie:<id>` or `series:<id>`. Empty when the owner said so by hand.
    pub item_ref: Option<String>,
    pub library_root_id: Option<String>,
    /// The people who asked for it and can watch it now.
    pub user_ids: Vec<String>,
}
