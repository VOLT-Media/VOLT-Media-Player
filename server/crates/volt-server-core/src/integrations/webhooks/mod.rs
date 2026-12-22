//! Webhooks: VOLT tells an address the owner chose when something happens.
//!
//! The JSON form follows the Standard Webhooks headers and signature
//! (<https://www.standardwebhooks.com>), so existing libraries can check it. Discord
//! and Slack get the one-line summary in the form they expect.

pub(super) mod message;
mod service;
mod store;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

pub use service::WebhookService;
pub(super) use store::enqueue_tx;

pub const EVENT_TYPES: [&str; 11] = [
    "playback.started",
    "playback.paused",
    "playback.resumed",
    "playback.stopped",
    "library.titles_added",
    "recording.completed",
    "recording.failed",
    "server.problem",
    "server.problem_cleared",
    "user.created",
    "user.sign_in_failed",
];
const TEST_EVENT: &str = "webhook.test";
const MAX_NAME_LENGTH: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookFormat {
    Json,
    Discord,
    Slack,
}

impl WebhookFormat {
    fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Discord => "discord",
            Self::Slack => "slack",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "discord" => Self::Discord,
            "slack" => Self::Slack,
            _ => Self::Json,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WebhookInput {
    pub name: String,
    pub url: String,
    pub format: WebhookFormat,
    pub events: Vec<String>,
    pub allow_home_network: bool,
    pub enabled: bool,
}

impl WebhookInput {
    fn cleaned(mut self) -> Result<Self> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            bail!("Give the webhook a name.");
        }
        if self.name.chars().count() > MAX_NAME_LENGTH {
            bail!("Use a name of at most {MAX_NAME_LENGTH} characters.");
        }
        if let Some(unknown) = self.events.iter().find(|event| !EVENT_TYPES.contains(&event.as_str())) {
            bail!("VOLT has no event called {unknown}.");
        }
        self.events.sort();
        self.events.dedup();
        if self.events.is_empty() {
            bail!("Choose at least one event.");
        }
        Ok(self)
    }
}

/// One webhook as the settings page shows it. The signing secret is never part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: String,
    pub name: String,
    pub url: String,
    pub format: WebhookFormat,
    pub events: Vec<String>,
    pub allow_home_network: bool,
    pub enabled: bool,
    pub created_at_ms: i64,
    /// The newest delivery that is over, whichever way it went.
    pub last_delivery: Option<Delivery>,
    pub waiting: i64,
}

/// A new webhook, or one with a new secret. This is the only time the secret is shown.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSecret {
    pub id: String,
    pub secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    Pending,
    Delivered,
    Failed,
}

impl DeliveryState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "pending" => Self::Pending,
            "delivered" => Self::Delivered,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub id: String,
    pub event_type: String,
    pub summary: String,
    pub state: DeliveryState,
    pub attempts: i64,
    pub next_attempt_at_ms: i64,
    pub response_status: Option<i64>,
    pub error: Option<String>,
    pub created_at_ms: i64,
    pub finished_at_ms: Option<i64>,
}
