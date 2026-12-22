//! Tells the owner when a newer VOLT release exists. VOLT never installs it.
//!
//! The server asks GitHub for VOLT's published releases shortly after it starts
//! and then once a day. The request carries no account, library or installation
//! details. Admins can switch it off in the admin app, and
//! `VOLT_UPDATE_CHECK_ENABLED=false` switches it off for the whole deployment.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use semver::Version;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::common::time::TimestampMs;

use crate::configuration::service::ConfigurationService;

/// The version users see. Release builds set `VOLT_RELEASE_VERSION` to the tag,
/// which can carry a suffix such as `-beta.1` that Cargo.toml does not.
pub const CURRENT_VERSION: &str = match option_env!("VOLT_RELEASE_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};

const RELEASES_API: &str =
    "https://api.github.com/repos/VOLT-Media/VOLT-Media-Player/releases?per_page=30";
const RELEASES_PAGE: &str = "https://github.com/VOLT-Media/VOLT-Media-Player/releases";
const SETTINGS_SECTION: &str = "volt-updates";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MANUAL_CHECK_COOLDOWN_MS: u64 = 60 * 1000;
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableRelease {
    pub version: String,
    pub url: String,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current_version: &'static str,
    /// Set only when the release is newer than this server.
    pub available: Option<AvailableRelease>,
    pub checks_enabled: bool,
    /// The deployment's environment switched checks off, so the setting is fixed.
    pub checks_locked_off: bool,
    pub last_checked_at_ms: Option<u64>,
    pub last_error: Option<String>,
    /// `docker`, `windows`, `macos` or `linux`: decides the update steps shown.
    pub package_kind: String,
}

#[derive(Debug, Default)]
struct CheckState {
    available: Option<AvailableRelease>,
    last_attempt_at_ms: Option<u64>,
    last_checked_at_ms: Option<u64>,
    last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateService {
    configuration: ConfigurationService,
    releases_url: String,
    locked_off: bool,
    state: Arc<Mutex<CheckState>>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<String>,
}

impl UpdateService {
    pub fn new(configuration: ConfigurationService) -> Self {
        let locked_off = std::env::var("VOLT_UPDATE_CHECK_ENABLED").is_ok_and(|value| {
            matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off")
        });
        Self::with_source(configuration, RELEASES_API.to_string(), locked_off)
    }

    fn with_source(
        configuration: ConfigurationService,
        releases_url: String,
        locked_off: bool,
    ) -> Self {
        Self {
            configuration,
            releases_url,
            locked_off,
            state: Arc::default(),
        }
    }

    pub fn checks_enabled(&self) -> Result<bool> {
        if self.locked_off {
            return Ok(false);
        }
        Ok(self
            .configuration
            .override_value(SETTINGS_SECTION)?
            .and_then(|value| value.get("checksEnabled")?.as_bool())
            .unwrap_or(true))
    }

    pub fn set_checks_enabled(&self, enabled: bool) -> Result<UpdateStatus> {
        if self.locked_off && enabled {
            bail!("Update checks are switched off by VOLT_UPDATE_CHECK_ENABLED on this server.");
        }
        self.configuration
            .save_override(SETTINGS_SECTION, json!({ "checksEnabled": enabled }))?;
        self.status()
    }

    pub fn status(&self) -> Result<UpdateStatus> {
        let checks_enabled = self.checks_enabled()?;
        let state = self.state.lock();
        Ok(UpdateStatus {
            current_version: CURRENT_VERSION,
            available: state.available.clone(),
            checks_enabled,
            checks_locked_off: self.locked_off,
            last_checked_at_ms: state.last_checked_at_ms,
            last_error: state.last_error.clone(),
            package_kind: package_kind(),
        })
    }

    /// An admin's "Check now". Repeated presses within a minute reuse the last answer.
    pub async fn check_now(&self) -> Result<UpdateStatus> {
        if self.locked_off {
            bail!("Update checks are switched off by VOLT_UPDATE_CHECK_ENABLED on this server.");
        }
        let recent = self.state.lock().last_attempt_at_ms.is_some_and(|at| {
            TimestampMs::now().0.saturating_sub(at) < MANUAL_CHECK_COOLDOWN_MS
        });
        if !recent {
            self.refresh().await;
        }
        self.status()
    }

    /// Returns whether the check succeeded. A failure keeps the last known release.
    async fn refresh(&self) -> bool {
        self.state.lock().last_attempt_at_ms = Some(TimestampMs::now().0);
        let result = self.fetch_available().await;
        let mut state = self.state.lock();
        match result {
            Ok(available) => {
                if let Some(release) = &available
                    && state.available.as_ref() != Some(release)
                {
                    tracing::info!(version = %release.version, "a newer VOLT release is available");
                }
                state.available = available;
                state.last_checked_at_ms = Some(TimestampMs::now().0);
                state.last_error = None;
                true
            }
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "could not check for VOLT updates");
                state.last_error =
                    Some("VOLT couldn't reach GitHub to check for updates.".to_string());
                false
            }
        }
    }

    async fn fetch_available(&self) -> Result<Option<AvailableRelease>> {
        let client = reqwest::Client::builder()
            .user_agent("VOLT-Server")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()?;
        let mut response = client
            .get(&self.releases_url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("request failed")?
            .error_for_status()?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                bail!("the release list is too large");
            }
            body.extend_from_slice(&chunk);
        }
        let releases = serde_json::from_slice::<Vec<GithubRelease>>(&body)
            .context("the release list was not understood")?;
        newest_update(CURRENT_VERSION, &releases)
    }

    pub fn spawn(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            let mut wait = FIRST_CHECK_DELAY;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return;
                        }
                        continue;
                    }
                }
                // Look again hourly while switched off, so turning checks on needs no restart.
                wait = match service.checks_enabled() {
                    Ok(true) if service.refresh().await => CHECK_INTERVAL,
                    _ => RETRY_INTERVAL,
                };
            }
        })
    }
}

/// The highest published release above `current`. Prereleases are offered only to
/// servers that already run one.
fn newest_update(current: &str, releases: &[GithubRelease]) -> Result<Option<AvailableRelease>> {
    let current = Version::parse(current).context("this build has no valid version")?;
    Ok(releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let tag = release.tag_name.trim();
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
            let prerelease = release.prerelease || !version.pre.is_empty();
            (version > current && (!prerelease || !current.pre.is_empty()))
                .then_some((version, tag, release))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(version, tag, release)| AvailableRelease {
            version: version.to_string(),
            // Built from the validated tag instead of trusting a link in the response.
            url: format!("{RELEASES_PAGE}/tag/{tag}"),
            published_at: release.published_at.clone(),
        }))
}

fn package_kind() -> String {
    std::env::var("VOLT_PACKAGE_KIND")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| std::env::consts::OS.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::{Value, json};

    use super::*;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;

    fn release(tag: &str) -> GithubRelease {
        GithubRelease {
            tag_name: tag.to_string(),
            draft: false,
            prerelease: tag.contains('-'),
            published_at: None,
        }
    }

    fn newest(current: &str, tags: &[&str]) -> Option<String> {
        let releases = tags.iter().map(|tag| release(tag)).collect::<Vec<_>>();
        newest_update(current, &releases)
            .unwrap()
            .map(|release| release.version)
    }

    #[test]
    fn picks_the_highest_newer_release_in_version_order() {
        assert_eq!(newest("0.9.0", &["v0.9.0", "v0.10.0", "v0.9.5"]).as_deref(), Some("0.10.0"));
        assert_eq!(newest("0.10.0", &["v0.9.5", "v0.10.0"]), None);
        assert_eq!(newest("0.1.0", &[]), None);
    }

    #[test]
    fn offers_prereleases_only_to_prerelease_servers() {
        assert_eq!(newest("0.1.0", &["v0.2.0-beta.1"]), None);
        assert_eq!(newest("0.2.0-beta.1", &["v0.2.0-beta.2"]).as_deref(), Some("0.2.0-beta.2"));
        assert_eq!(
            newest("0.2.0-beta.1", &["v0.2.0-beta.2", "v0.2.0"]).as_deref(),
            Some("0.2.0")
        );
        let mut flagged = release("v0.3.0");
        flagged.prerelease = true;
        assert_eq!(newest_update("0.1.0", &[flagged]).unwrap(), None);
    }

    #[test]
    fn ignores_drafts_and_tags_that_are_not_versions() {
        let mut draft = release("v9.0.0");
        draft.draft = true;
        let releases = [draft, release("nightly"), release("v1/../../evil"), release("v0.2.0")];
        let update = newest_update("0.1.0", &releases).unwrap().unwrap();
        assert_eq!(update.version, "0.2.0");
        assert_eq!(update.url, format!("{RELEASES_PAGE}/tag/v0.2.0"));
    }

    #[test]
    fn this_build_has_a_valid_version() {
        Version::parse(CURRENT_VERSION).unwrap();
    }

    async fn service(root: &std::path::Path, url: String, locked_off: bool) -> UpdateService {
        let config = crate::AppConfig {
            database_path: root.join("volt.sqlite3"),
            ..Default::default()
        };
        let datastore =
            DatastoreAssembly::connect(config.datastore_config(MigrationMode::Apply).unwrap())
                .await
                .unwrap();
        let configuration = ConfigurationService::new(datastore.datastore());
        UpdateService::with_source(configuration, url, locked_off)
    }

    async fn release_server(status: StatusCode, body: Value) -> (String, Arc<AtomicU32>) {
        let hits = Arc::new(AtomicU32::new(0));
        let counter = hits.clone();
        let app = Router::new().route(
            "/releases",
            get(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                async move { (status, Json(body)).into_response() }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/releases", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, hits)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn check_now_reports_an_update_and_reuses_a_recent_answer() {
        let root = tempfile::tempdir().unwrap();
        let body = json!([{ "tag_name": "v99.0.0", "published_at": "2027-01-02T03:04:05Z" }]);
        let (url, hits) = release_server(StatusCode::OK, body).await;
        let service = service(root.path(), url, false).await;
        assert_eq!(service.status().unwrap().available, None);

        let status = service.check_now().await.unwrap();
        assert_eq!(status.available.unwrap().version, "99.0.0");
        assert!(status.last_checked_at_ms.is_some());
        service.check_now().await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failures_are_reported_and_keep_the_known_release() {
        let root = tempfile::tempdir().unwrap();
        let (url, _) = release_server(StatusCode::FORBIDDEN, json!({})).await;
        let service = service(root.path(), url, false).await;
        let known = AvailableRelease {
            version: "99.0.0".into(),
            url: String::new(),
            published_at: None,
        };
        service.state.lock().available = Some(known.clone());

        let status = service.check_now().await.unwrap();
        assert!(status.last_error.is_some());
        assert_eq!(status.last_checked_at_ms, None);
        assert_eq!(status.available, Some(known));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_setting_is_saved_and_the_environment_lock_wins() {
        let root = tempfile::tempdir().unwrap();
        let open = service(root.path(), String::new(), false).await;
        assert!(open.checks_enabled().unwrap());
        assert!(!open.set_checks_enabled(false).unwrap().checks_enabled);
        assert!(open.set_checks_enabled(true).unwrap().checks_enabled);

        let locked = UpdateService::with_source(open.configuration.clone(), String::new(), true);
        assert!(!locked.status().unwrap().checks_enabled);
        assert!(locked.set_checks_enabled(true).is_err());
        assert!(locked.check_now().await.is_err());
    }
}
