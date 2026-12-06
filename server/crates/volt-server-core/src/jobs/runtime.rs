use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::warn;

use crate::jobs::service::JobsService;

#[derive(Debug)]
pub struct JobsRuntime {
    handles: Vec<JoinHandle<()>>,
}

impl JobsRuntime {
    pub fn spawn(service: JobsService, shutdown: watch::Receiver<bool>) -> Self {
        let recovery_handle = tokio::spawn(run_startup_recovery(service.clone()));
        let scheduler_handle = tokio::spawn(run_scheduler_loop(
            service.clone(),
            shutdown.clone(),
            Duration::from_secs(5),
        ));
        let dispatcher_handle = tokio::spawn(run_dispatcher_loop(
            service,
            shutdown.clone(),
            Duration::from_secs(1),
        ));

        Self {
            handles: vec![recovery_handle, scheduler_handle, dispatcher_handle],
        }
    }

    pub async fn wait(self) {
        for handle in self.handles {
            let _ = handle.await;
        }
    }

    pub fn into_handles(self) -> Vec<JoinHandle<()>> {
        self.handles
    }
}

async fn run_startup_recovery(service: JobsService) {
    if let Err(error) = service.perform_startup_recovery() {
        warn!("failed to recover in-flight jobs on startup: {error}");
    }
}

async fn run_scheduler_loop(
    service: JobsService,
    mut shutdown: watch::Receiver<bool>,
    interval_duration: Duration,
) {
    let mut interval = tokio::time::interval(interval_duration);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = service.scheduler_tick() {
                    warn!("failed to schedule due jobs: {error}");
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

async fn run_dispatcher_loop(
    service: JobsService,
    mut shutdown: watch::Receiver<bool>,
    interval_duration: Duration,
) {
    let mut interval = tokio::time::interval(interval_duration);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = service.dispatcher_tick(shutdown.clone()) {
                    warn!("failed to dispatch queued jobs: {error}");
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tempfile::tempdir;
    use tokio::sync::watch;

    use super::JobsRuntime;
    use crate::audit::service::AuditService;
    use crate::config::AppConfig;
    use crate::event_bus::EventBus;
    use crate::jobs::service::JobsService;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;
    use crate::retention::service::EventRetentionService;

    #[tokio::test]
    async fn runtime_starts_and_stops_cleanly() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        let datastore =
            DatastoreAssembly::connect(config.datastore_config(MigrationMode::Apply)?).await?;
        let service = JobsService::new(
            datastore.jobs_store(),
            AuditService::new(datastore.audit_store()),
            Arc::new(EventBus::default()),
            EventRetentionService::new(datastore.retention_store()),
            2,
        )?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let runtime = JobsRuntime::spawn(service, shutdown_rx);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = shutdown_tx.send(true);
        runtime.wait().await;
        Ok(())
    }
}
