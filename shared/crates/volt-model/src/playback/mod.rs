pub mod capability;
pub mod model;
pub mod session;
pub mod state;

pub const PLAYBACK_DECISION_ISSUED_TOPIC: &str = "playback.decision_issued";
pub const PLAYBACK_STARTED_TOPIC: &str = "playback.started";
pub const PLAYBACK_PROGRESS_REPORTED_TOPIC: &str = "playback.progress_reported";
pub const PLAYBACK_BOOKMARK_UPDATED_TOPIC: &str = "playback.bookmark_updated";
pub const PLAYBACK_SEEKED_TOPIC: &str = "playback.seeked";
pub const PLAYBACK_ENDED_TOPIC: &str = "playback.ended";
