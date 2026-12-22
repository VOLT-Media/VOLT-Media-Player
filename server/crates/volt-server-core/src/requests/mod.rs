//! People ask the owner for movies and shows that aren't in a library.
//!
//! The owner approves or declines. An approved request can be passed to the owner's own
//! Radarr or Sonarr. Whoever asked is told once the title is in a library they can see,
//! however it got there.

mod downloader;
mod service;
mod store;

use serde::{Deserialize, Serialize};

pub use downloader::{ServiceCheck, ServiceInput};
pub use service::RequestService;
pub(crate) use store::NewRequest;

use crate::metadata::model::TitleKind;

/// How many undecided requests one person can have.
pub const MAX_WAITING_PER_PERSON: i64 = 20;
const MAX_REASON_LENGTH: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Movie,
    Series,
}

impl RequestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }

    fn parse(value: &str) -> Self {
        if value == "series" { Self::Series } else { Self::Movie }
    }

    /// The program that looks after titles of this kind.
    pub fn service_name(self) -> &'static str {
        match self {
            Self::Movie => "Radarr",
            Self::Series => "Sonarr",
        }
    }
}

impl From<RequestKind> for TitleKind {
    fn from(kind: RequestKind) -> Self {
        match kind {
            RequestKind::Movie => Self::Movie,
            RequestKind::Series => Self::Series,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Waiting,
    Approved,
    Declined,
    /// In a library that at least one person who asked can see.
    Arrived,
}

impl RequestState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::Arrived => "arrived",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "approved" => Self::Approved,
            "declined" => Self::Declined,
            "arrived" => Self::Arrived,
            _ => Self::Waiting,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SendState {
    Waiting,
    Sent,
    Failed,
}

impl SendState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "sent" => Self::Sent,
            "failed" => Self::Failed,
            _ => Self::Waiting,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleRequest {
    pub id: String,
    pub kind: RequestKind,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub state: RequestState,
    /// Why it was declined.
    pub reason: Option<String>,
    pub send_state: Option<SendState>,
    pub send_note: Option<String>,
    pub next_send_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub people: Vec<Requester>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Requester {
    pub user_id: String,
    pub name: String,
    pub asked_at_ms: i64,
    pub arrived: bool,
    #[serde(skip)]
    pub item_id: Option<String>,
    /// The title is in a library, but not in one this person can watch.
    pub cannot_see_it: bool,
}

/// A linked Radarr or Sonarr. Its API key is never part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedService {
    pub kind: RequestKind,
    pub url: String,
    pub allow_home_network: bool,
    pub quality_profile_id: i64,
    pub root_folder: String,
    pub monitor: String,
    pub search_now: bool,
}
