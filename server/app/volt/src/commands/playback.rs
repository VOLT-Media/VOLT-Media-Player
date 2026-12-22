use anyhow::Result;
use clap::{Args, Subcommand};
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct PlaybackArgs {
    #[command(subcommand)]
    pub command: PlaybackCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum PlaybackCommand {
    /// Clear out expired playback sessions and temporary files nothing is using.
    Cleanup,
    /// Delete all temporary playback files. Refuses while any of them are in use.
    ResetHlsWorkdir,
}

pub fn run(app: &App, args: PlaybackArgs) -> Result<()> {
    let actor = app.system_actor();
    let report = match args.command {
        PlaybackCommand::Cleanup => app.cleanup_playback_runtime(&actor)?,
        PlaybackCommand::ResetHlsWorkdir => app.reset_playback_hls_workdir(&actor)?,
    };
    println!(
        "playback_cleanup removed_work_directories={} workspace_usage_bytes={}",
        report.removed_work_directories, report.workspace_usage_bytes
    );
    Ok(())
}
