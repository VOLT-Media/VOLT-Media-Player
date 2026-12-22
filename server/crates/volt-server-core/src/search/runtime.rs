use std::ffi::OsString;
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use anyhow::{Result, anyhow};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tracing::warn;

use crate::runtime::process::{ManagedProcess, ManagedProcessSpec};
use crate::search::backend::SearchBackendError;
use crate::search::service::SearchService;

const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(250);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const HEALTH_INTERVAL: Duration = Duration::from_secs(5);
const RESTART_BACKOFF_MAX_SECS: u64 = 30;
const TERMINATION_GRACE_PERIOD: Duration = Duration::from_secs(5);
const PORT_PROBE_ATTEMPTS: u16 = 10;

#[derive(Debug)]
pub struct SearchRuntime {
    handles: Vec<JoinHandle<()>>,
}

impl SearchRuntime {
    pub fn spawn(service: SearchService, shutdown: watch::Receiver<bool>) -> Self {
        let (wake_tx, wake_rx) = mpsc::unbounded_channel();
        let event_handle = tokio::spawn(run_event_listener(
            service.clone(),
            wake_tx,
            shutdown.clone(),
        ));
        let runtime_handle = tokio::spawn(run_runtime_loop(service, wake_rx, shutdown));
        Self {
            handles: vec![event_handle, runtime_handle],
        }
    }

    pub fn into_handles(self) -> Vec<JoinHandle<()>> {
        self.handles
    }
}

async fn run_event_listener(
    service: SearchService,
    wake_tx: mpsc::UnboundedSender<()>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut receiver = service.event_bus().subscribe();
    loop {
        tokio::select! {
            event = receiver.recv() => {
                match event {
                    Ok(event) => {
                        if let Err(error) = service.observe_event_sequence(event.sequence) {
                            warn!("failed to observe durable event sequence for search: {error}");
                        }
                        let _ = wake_tx.send(());
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = wake_tx.send(());
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

async fn run_runtime_loop(
    service: SearchService,
    mut wake_rx: mpsc::UnboundedReceiver<()>,
    mut shutdown: watch::Receiver<bool>,
) {
    if !service.is_enabled() {
        service.mark_disabled();
        return;
    }

    let expected_version = match service.expected_meili_version_prefix() {
        Ok(version) => version,
        Err(error) => {
            warn!("failed to load bundled meili pin metadata: {error}");
            return;
        }
    };

    let mut backoff_secs = 1_u64;
    loop {
        if *shutdown.borrow() {
            break;
        }

        let binary_path = match service.resolve_binary_path() {
            Ok(Some(path)) => path,
            Ok(None) => {
                let error = SearchBackendError::Unconfigured;
                let _ = service.mark_degraded(None, None, &error);
                if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                    break;
                }
                backoff_secs = next_backoff(backoff_secs);
                continue;
            }
            Err(error) => {
                let backend_error = SearchBackendError::Request(error.to_string());
                let _ = service.mark_degraded(None, None, &backend_error);
                if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                    break;
                }
                backoff_secs = next_backoff(backoff_secs);
                continue;
            }
        };

        if let Err(error) = fs::create_dir_all(service.data_dir()) {
            let backend_error = SearchBackendError::Request(error.to_string());
            let _ = service.mark_degraded(
                Some(binary_path.display().to_string()),
                None,
                &backend_error,
            );
            if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                break;
            }
            backoff_secs = next_backoff(backoff_secs);
            continue;
        }

        let bind_addr = match choose_bind_addr(service.preferred_bind_addr()) {
            Ok(bind_addr) => bind_addr,
            Err(error) => {
                let backend_error = SearchBackendError::Request(error.to_string());
                let _ = service.mark_degraded(
                    Some(binary_path.display().to_string()),
                    None,
                    &backend_error,
                );
                if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                    break;
                }
                backoff_secs = next_backoff(backoff_secs);
                continue;
            }
        };
        let master_key = random_master_key();
        let base_url = format!("http://{bind_addr}");
        service.mark_starting(Some(binary_path.display().to_string()));
        service.configure_backend_connection(base_url, master_key.clone());

        // It otherwise makes these folders where VOLT was started, which may be read-only.
        let beside_data = |name: &str| service.data_dir().with_file_name(name).into_os_string();
        let args = vec![
            OsString::from("--http-addr"),
            OsString::from(bind_addr.to_string()),
            OsString::from("--db-path"),
            OsString::from(service.data_dir().display().to_string()),
            OsString::from("--dump-dir"),
            beside_data("dumps"),
            OsString::from("--snapshot-dir"),
            beside_data("snapshots"),
            OsString::from("--no-analytics"),
            // VOLT asks every few seconds whether it is well, and it logs every question.
            OsString::from("--log-level"),
            OsString::from("WARN"),
        ];
        let mut process = match ManagedProcess::spawn(ManagedProcessSpec {
            label: "search.meili".to_string(),
            program: binary_path.clone(),
            args,
            env: vec![("MEILI_MASTER_KEY".to_string(), master_key)],
            current_dir: None,
        }) {
            Ok(process) => process,
            Err(error) => {
                let backend_error = SearchBackendError::Unreachable(error.to_string());
                let _ = service.mark_degraded(
                    Some(binary_path.display().to_string()),
                    None,
                    &backend_error,
                );
                service.clear_backend_connection();
                if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                    break;
                }
                backoff_secs = next_backoff(backoff_secs);
                continue;
            }
        };

        let startup_result =
            wait_for_backend_ready(&service, &expected_version, &binary_path).await;
        if let Err(error) = startup_result {
            let _ = service.mark_degraded(Some(binary_path.display().to_string()), None, &error);
            let _ = process.terminate(TERMINATION_GRACE_PERIOD).await;
            service.clear_backend_connection();
            if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
                break;
            }
            backoff_secs = next_backoff(backoff_secs);
            continue;
        }

        if let Ok(version) = service
            .validate_backend_version_checked(&expected_version)
            .await
        {
            service.mark_ready(binary_path.display().to_string(), version);
        }
        if let Err(error) = service.sync_once().await {
            warn!("initial search sync failed: {error}");
        }
        backoff_secs = 1;

        let mut interval = tokio::time::interval(HEALTH_INTERVAL);
        let mut restart_required = false;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    match process.try_wait().await {
                        Ok(Some(status)) => {
                            let error = SearchBackendError::Unreachable(format!("meilisearch exited with status {status}"));
                            let _ = service.mark_degraded(Some(binary_path.display().to_string()), None, &error);
                            restart_required = true;
                            break;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let backend_error = SearchBackendError::Request(error.to_string());
                            let _ = service.mark_degraded(Some(binary_path.display().to_string()), None, &backend_error);
                            restart_required = true;
                            break;
                        }
                    }

                    if let Ok(sequence) = service.latest_event_sequence() {
                        let _ = service.observe_event_sequence(sequence);
                    }

                    match service.validate_backend_version_checked(&expected_version).await {
                        Ok(version) => {
                            service.mark_ready(binary_path.display().to_string(), version);
                            if let Err(error) = service.sync_once().await {
                                warn!("periodic search sync failed: {error}");
                            }
                        }
                        Err(error) => {
                            let _ = service.mark_degraded(Some(binary_path.display().to_string()), None, &error);
                            restart_required = true;
                            break;
                        }
                    }
                }
                Some(_) = wake_rx.recv() => {
                    if let Err(error) = service.sync_once().await {
                        warn!("event-driven search sync failed: {error}");
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }

        let _ = process.terminate(TERMINATION_GRACE_PERIOD).await;
        service.clear_backend_connection();
        if *shutdown.borrow() {
            break;
        }
        if !restart_required {
            continue;
        }
        if wait_for_restart(&mut shutdown, Duration::from_secs(backoff_secs)).await {
            break;
        }
        backoff_secs = next_backoff(backoff_secs);
    }
}

async fn wait_for_backend_ready(
    service: &SearchService,
    expected_version: &str,
    binary_path: &std::path::Path,
) -> std::result::Result<(), SearchBackendError> {
    let started = std::time::Instant::now();
    while started.elapsed() < STARTUP_TIMEOUT {
        match service
            .validate_backend_version_checked(expected_version)
            .await
        {
            Ok(version) => {
                service.mark_ready(binary_path.display().to_string(), version);
                return Ok(());
            }
            Err(SearchBackendError::Unreachable(_)) => {
                tokio::time::sleep(STARTUP_POLL_INTERVAL).await;
            }
            Err(other) => return Err(other),
        }
    }
    Err(SearchBackendError::Unreachable(
        "timed out waiting for meilisearch readiness".to_string(),
    ))
}

fn choose_bind_addr(preferred: SocketAddr) -> Result<SocketAddr> {
    for offset in 0..PORT_PROBE_ATTEMPTS {
        let candidate = SocketAddr::new(preferred.ip(), preferred.port().saturating_add(offset));
        if TcpListener::bind(candidate).is_ok() {
            return Ok(candidate);
        }
    }
    Err(anyhow!(
        "failed to find an available loopback port near {}",
        preferred
    ))
}

fn random_master_key() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn next_backoff(current: u64) -> u64 {
    (current.saturating_mul(2)).clamp(1, RESTART_BACKOFF_MAX_SECS)
}

async fn wait_for_restart(shutdown: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::choose_bind_addr;
    use crate::config::AppConfig;
    use crate::event_bus::EventBus;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::event_store::EventLogStore;
    use crate::persistence::migrations::MigrationMode;
    use crate::persistence::sql::runtime::StoreDatastore;
    use crate::search::runtime::random_master_key;
    use crate::search::service::SearchService;

    fn datastore_parts(config: &AppConfig) -> anyhow::Result<(EventLogStore, StoreDatastore)> {
        let datastore = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(DatastoreAssembly::connect(
                config.datastore_config(MigrationMode::Apply)?,
            ))?;
        Ok((
            (*datastore.event_log_store()).clone(),
            datastore.datastore(),
        ))
    }

    #[test]
    fn picks_an_available_bind_addr() -> anyhow::Result<()> {
        let candidate = choose_bind_addr("127.0.0.1:7710".parse()?)?;
        assert!(candidate.port() >= 7710);
        Ok(())
    }

    #[test]
    fn generates_non_empty_master_keys() {
        assert!(!random_master_key().is_empty());
    }

    #[test]
    fn disabled_search_initializes_disabled_status() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.search_data_dir = temp.path().join("search-data");
        config.search_enabled = false;
        let (event_log, datastore) = datastore_parts(&config)?;
        let service =
            SearchService::new(&config, Arc::new(EventBus::default()), event_log, datastore)?;
        assert!(matches!(
            service.status().state,
            volt_model::search::SearchState::Disabled
        ));
        Ok(())
    }
}
