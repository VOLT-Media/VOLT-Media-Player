use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::warn;

use crate::library::persistence::StoreLibraryRepository;
use crate::playback::service::PlaybackService;

#[derive(Debug)]
pub struct PlaybackRuntime {
    handles: Vec<JoinHandle<()>>,
}

impl PlaybackRuntime {
    pub fn spawn(
        service: PlaybackService<StoreLibraryRepository>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        let recovery_service = service.clone();
        let recovery_handle = tokio::spawn(async move {
            if let Err(error) = recovery_service.recover_streaming_state() {
                warn!("playback startup recovery failed: {error:#}");
            }
        });

        let tick_handle = tokio::spawn(run_runtime_loop(service.clone(), shutdown.clone()));
        let shutdown_handle = tokio::spawn(run_shutdown_loop(service, shutdown));
        Self {
            handles: vec![recovery_handle, tick_handle, shutdown_handle],
        }
    }

    pub fn into_handles(self) -> Vec<JoinHandle<()>> {
        self.handles
    }
}

async fn run_runtime_loop(
    service: PlaybackService<StoreLibraryRepository>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = service.runtime_tick() {
                    warn!("playback runtime tick failed: {error:#}");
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

async fn run_shutdown_loop(
    service: PlaybackService<StoreLibraryRepository>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        match shutdown.changed().await {
            Ok(_) if *shutdown.borrow() => {
                service.shutdown_workers();
                break;
            }
            Ok(_) => {}
            Err(_) => {
                service.shutdown_workers();
                break;
            }
        }
    }
}
