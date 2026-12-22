use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::App;

impl App {
    pub(super) fn spawn_server_events(
        &self,
        shutdown: watch::Receiver<bool>,
    ) -> Vec<JoinHandle<()>> {
        let config = self.config.clone();
        let backups = self.backups.clone();
        let configuration = self.configuration.clone();
        let storage = move || {
            let mut folders = vec![
                config.database_path.clone(),
                config.playback_hls_root_dir.clone(),
                config.trickplay_artifacts_dir.clone(),
            ];
            folders.extend(backups.directory().ok());
            folders.extend(
                crate::live_tv::dvr::recording_directory(&configuration)
                    .ok()
                    .flatten(),
            );
            folders
        };
        self.server_events.spawn(storage, shutdown)
    }
}
