use super::{SECTION, Settings, Source, network, save_cache, save_channels};
use crate::configuration::service::ConfigurationService;
use anyhow::Result;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RefreshMode {
    Scheduled,
    Manual,
    Playback,
}

// Refreshes share a gate so a page full of viewers cannot multiply tuner/guide
// downloads. Configuration writes use the separate existing edit lock.
static FETCH: Mutex<()> = Mutex::new(());
static ATTEMPTS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn due(source: &Source, mode: RefreshMode, now: i64) -> (bool, bool) {
    let channel_interval = if mode == RefreshMode::Scheduled {
        300_000
    } else {
        60_000
    };
    let guide_interval = if source.device_guide && source.guide_url.is_none() {
        24 * 3_600_000 // HDHomeRun's hosted guide has a separate daily refresh.
    } else if mode == RefreshMode::Manual {
        60_000
    } else if source.guide_message.is_some() {
        300_000
    } else {
        4 * 3_600_000
    };
    (
        now - source.refreshed_at >= channel_interval,
        mode != RefreshMode::Playback && now - source.guide_checked_at >= guide_interval,
    )
}

pub fn refresh_due(store: &ConfigurationService, mode: RefreshMode) -> Result<()> {
    let Ok(_fetch) = FETCH.try_lock() else {
        return Ok(());
    };
    let settings: Settings = store
        .override_value(SECTION)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    if !settings.enabled {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp_millis();
    for source in settings.sources {
        if source.kind == "kodi" {
            continue;
        }
        let (channels_due, guide_due) = due(&source, mode, now);
        if !channels_due && !guide_due {
            continue;
        }
        {
            let mut attempts = ATTEMPTS.get_or_init(Default::default).lock().unwrap();
            attempts.retain(|_, at| at.elapsed() < Duration::from_secs(300));
            if attempts
                .get(&source.id)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
            {
                continue;
            }
            attempts.insert(source.id.clone(), Instant::now());
        }
        let refreshed = if guide_due {
            network::refresh(&source)
        } else {
            network::refresh_channels(&source)
        };
        match refreshed {
            Ok(refreshed) => {
                let _edit = crate::app::live_tv::edit_lock();
                let mut current: Settings = store
                    .override_value(SECTION)?
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default();
                if !current.enabled {
                    break;
                }
                if let Some(entry) = current.sources.iter_mut().find(|s| {
                    s.id == source.id
                        && s.url == source.url
                        && s.guide_url == source.guide_url
                        && s.device_guide == source.device_guide
                }) {
                    *entry = refreshed.clone();
                    if guide_due {
                        save_cache(store, &refreshed)?;
                    } else {
                        save_channels(store, &refreshed)?;
                    }
                    store.save_override(SECTION, serde_json::to_value(current)?)?;
                }
            }
            Err(error) => {
                tracing::warn!(source = %source.id, error = %error, "Live TV refresh failed; keeping the cached guide");
                if mode == RefreshMode::Manual {
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lineup_and_guide_have_independent_refresh_intervals() {
        let mut source: Source = serde_json::from_value(serde_json::json!({
            "id":"test", "name":"test", "kind":"m3u", "url":"http://127.0.0.1/playlist.m3u",
            "guideUrl":"http://127.0.0.1/xmltv.xml", "deviceGuide":false,"tunerCount":1,
            "refreshedAt":1000,"guideCheckedAt":1000,"guideMessage":null
        }))
        .unwrap();
        assert_eq!(due(&source, RefreshMode::Scheduled, 62_000), (false, false));
        assert_eq!(due(&source, RefreshMode::Playback, 62_000), (true, false));
        assert_eq!(due(&source, RefreshMode::Scheduled, 302_000), (true, false));
        assert_eq!(due(&source, RefreshMode::Manual, 62_000), (true, true));
        source.device_guide = true;
        source.guide_url = None;
        assert_eq!(due(&source, RefreshMode::Manual, 62_000), (true, false));
        assert_eq!(
            due(&source, RefreshMode::Scheduled, 86_402_000),
            (true, true)
        );
    }
}
