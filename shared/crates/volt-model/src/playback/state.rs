use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Created,
    Starting,
    Ready,
    Active,
    Seeking,
    Idle,
    Ended,
    Failed,
}

impl PlaybackState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Active => "active",
            Self::Seeking => "seeking",
            Self::Idle => "idle",
            Self::Ended => "ended",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "created" => Some(Self::Created),
            "starting" | "buffering" => Some(Self::Starting),
            "ready" => Some(Self::Ready),
            "active" | "playing" | "paused" => Some(Self::Active),
            "seeking" => Some(Self::Seeking),
            "idle" => Some(Self::Idle),
            "ended" | "stopped" => Some(Self::Ended),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}
