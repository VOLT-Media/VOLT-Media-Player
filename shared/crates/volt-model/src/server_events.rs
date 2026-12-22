//! Durable events about the server itself, for everything that tells people or other
//! systems what happened: notifications, webhooks and similar. They are kept in the
//! event log, so a reader that saves its own position misses nothing.

use serde::{Deserialize, Serialize};

pub const LIBRARY_TITLES_ADDED_TOPIC: &str = "library.titles_added";
pub const RECORDING_COMPLETED_TOPIC: &str = "live_tv.recording_completed";
pub const RECORDING_FAILED_TOPIC: &str = "live_tv.recording_failed";
pub const SERVER_PROBLEM_RAISED_TOPIC: &str = "server.problem_raised";
pub const SERVER_PROBLEM_CLEARED_TOPIC: &str = "server.problem_cleared";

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
