use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPolicy {
    pub remote_access_allowed: bool,
    pub playback_allowed: bool,
    pub download_allowed: bool,
    pub transcoding_allowed: bool,
    pub max_active_sessions: Option<u32>,
}

impl Default for UserPolicy {
    fn default() -> Self {
        Self {
            remote_access_allowed: true,
            playback_allowed: true,
            download_allowed: true,
            transcoding_allowed: true,
            max_active_sessions: None,
        }
    }
}
