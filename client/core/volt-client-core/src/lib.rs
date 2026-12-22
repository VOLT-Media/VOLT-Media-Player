pub mod accounts;
pub mod admin;
pub mod artifacts;
pub mod artwork;
pub mod audit;
pub mod auth;
pub mod collections;
pub mod config;
pub mod connect;
pub mod devices;
pub mod identity;
pub mod jobs;
pub mod library;
pub mod operations;
pub mod personalization;
pub mod playback;
pub mod playlists;
pub mod projection;
pub mod runtime;
pub mod saved_lists;
pub mod search;
pub mod subscriptions;
pub mod transport;

pub use config::ClientConfig;

#[derive(Debug, Clone)]
pub struct ClientCore {
    config: ClientConfig,
}

impl ClientCore {
    pub fn new(config: ClientConfig) -> Self {
        Self { config }
    }

    pub fn endpoint(&self) -> &str {
        &self.config.endpoint
    }

    pub fn subscriptions_url(&self) -> String {
        format!("{}/graphql", self.config.endpoint.trim_end_matches('/'))
    }

    pub fn primary_artwork_url(&self, item_id: &str) -> String {
        artwork::delivery::primary_artwork_url(self.endpoint(), item_id)
    }
}
