use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Args;
use tracing::{error, info};
use volt_server_api::ServeOutcome;
use volt_server_core::backups::restore;
use volt_server_core::{App, AppConfig};

#[derive(Debug, Clone, Default, Args)]
pub struct ServeArgs {
    /// The address and port to accept connections on [default: 127.0.0.1:7070]. Use 0.0.0.0:7070 to let other devices connect.
    #[arg(long)]
    pub listen: Option<SocketAddr>,
}

pub async fn run(mut config: AppConfig, args: ServeArgs) -> Result<()> {
    let listen = args.listen.unwrap_or(config.listen_addr);
    // Everything that tells apps where this server is reads the configuration.
    config.listen_addr = listen;
    loop {
        let app = Arc::new(open(&config).await?);
        app.publish_system_event("server.started")?;
        match volt_server_api::serve(app, listen).await? {
            ServeOutcome::Stopped => return Ok(()),
            ServeOutcome::Restart => {}
        }
    }
}

/// Opens the server's data, putting a waiting restore in place first. If the restored
/// data does not open, the server comes back with the data it had before.
async fn open(config: &AppConfig) -> Result<App> {
    let Some(restore) = restore::apply_pending(config).context("restore the server backup")? else {
        return App::connect(config.clone()).await;
    };
    let result = match App::connect(config.clone()).await {
        Ok(app) => {
            let result = restore.commit()?;
            info!(backup = result.backup_file_name, "server restored from backup");
            if let Err(error) = app.record_restore_result(&result) {
                error!(%error, "could not note the restore in the activity log");
            }
            return Ok(app);
        }
        Err(error) => restore
            .roll_back(&format!("The restored data could not be opened: {error:#}"))
            .map(|()| error),
    };
    let error = result.context("put back the data from before the restore")?;
    error!(
        error = format!("{error:#}"),
        "the restore failed, so the server is using its previous data"
    );
    App::connect(config.clone()).await
}
