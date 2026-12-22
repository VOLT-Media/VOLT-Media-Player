//! Optional, server-owned Live TV. Sources are explicitly configured by an admin.
pub(crate) mod kodi_host;
pub mod network;
mod refresh;
pub mod stream;
pub(crate) mod dvr;
mod feed;
pub use refresh::{RefreshMode, refresh_due};
use serde::{Deserialize, Serialize};

pub const SECTION: &str = "volt-live-tv";
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub free_provider: String,
    pub sources: Vec<Source>,
    pub dvr: dvr::DvrSettings,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub url: String,
    pub guide_url: Option<String>,
    pub device_guide: bool,
    pub tuner_count: usize,
    #[serde(skip)]
    pub channels: Vec<Channel>,
    #[serde(skip)]
    pub programs: Vec<Program>,
    pub refreshed_at: i64,
    #[serde(default)]
    pub guide_checked_at: i64,
    pub guide_message: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub guide_id: String,
    pub name: String,
    pub number: String,
    pub group: String,
    pub url: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Program {
    pub channel_id: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub is_new: bool,
    pub starts_at: i64,
    pub ends_at: i64,
}

pub fn official_provider(value: &str) -> Option<(&'static str, &'static str)> {
    match value {
        "pluto" => Some(("Pluto TV", "https://pluto.tv/")),
        "plex" => Some(("Plex Live TV", "https://watch.plex.tv/live-tv")),
        _ => None,
    }
}

use crate::configuration::service::ConfigurationService;
pub fn channels(store: &ConfigurationService, id: &str) -> anyhow::Result<Vec<Channel>> {
    Ok(store
        .override_value(&format!("{SECTION}-channels-{id}"))?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
pub fn save_cache(store: &ConfigurationService, source: &Source) -> anyhow::Result<()> {
    save_channels(store, source)?;
    if source.guide_message.is_none() {
        store.save_override(
            &format!("{SECTION}-guide-{}", source.id),
            serde_json::to_value(&source.programs)?,
        )?;
    }
    Ok(())
}
pub fn save_channels(store: &ConfigurationService, source: &Source) -> anyhow::Result<()> {
    store.save_override(
        &format!("{SECTION}-channels-{}", source.id),
        serde_json::to_value(&source.channels)?,
    )?;
    Ok(())
}
pub(crate) fn spawn(
    store: ConfigurationService,
    root: std::path::PathBuf,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                value = shutdown.changed() => { if value.is_err() || *shutdown.borrow() { break; } },
                _ = tick.tick() => {
                    let store = store.clone();
                    let _ = tokio::task::spawn_blocking(move || refresh_due(&store, RefreshMode::Scheduled)).await;
                }
            }
        }
        stream::stop_root(&root);
        kodi_host::stop(&root);
    })
}
