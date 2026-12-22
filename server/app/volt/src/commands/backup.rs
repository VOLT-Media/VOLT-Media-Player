use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct BackupArgs {
    #[command(subcommand)]
    pub command: BackupCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum BackupCommand {
    /// Make a backup now. Safe while the server is running.
    Create {
        /// Leave out downloaded posters and thumbnails for a smaller file.
        #[arg(long)]
        no_artwork: bool,
        /// Also copy the backup to this file.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// List the backups in the backup folder.
    List,
    /// Prepare a restore. It takes effect the next time the server starts.
    Restore {
        /// The .voltbackup file to restore.
        file: PathBuf,
    },
}

pub fn run(app: &App, args: BackupArgs) -> Result<()> {
    let actor = app.system_actor();
    let action = app.cli_action_context();
    match args.command {
        BackupCommand::Create { no_artwork, output } => {
            if let Some(output) = &output {
                ensure!(!output.exists(), "{} already exists.", output.display());
            }
            let backup =
                app.create_backup_with_action(&action, &actor, no_artwork.then_some(false))?;
            println!(
                "backup={} size_bytes={}",
                backup.path.display(),
                backup.size_bytes
            );
            if let Some(output) = output {
                std::fs::copy(&backup.path, &output)
                    .with_context(|| format!("copy the backup to {}", output.display()))?;
                println!("copy={}", output.display());
            }
        }
        BackupCommand::List => {
            for backup in app.backups(&actor)? {
                println!(
                    "backup={} size_bytes={} created_at_ms={} readable={}",
                    backup.path.display(),
                    backup.size_bytes,
                    backup.created_at_ms(),
                    backup.manifest.is_some()
                );
            }
        }
        BackupCommand::Restore { file } => {
            app.restore_backup_file_with_action(&action, &actor, &file)?;
            println!("The backup is ready. Restart the VOLT server to finish the restore.");
        }
    }
    Ok(())
}
