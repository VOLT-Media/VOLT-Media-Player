mod commands;

use std::ffi::OsStr;
use std::io::IsTerminal;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use volt_server_core::{App, AppConfig};

#[derive(Debug, Parser)]
#[command(name = "volt")]
#[command(about = "Volt media server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    Serve(commands::serve::ServeArgs),
    Db(commands::db::DbArgs),
    Audit(commands::audit::AuditArgs),
    /// Make, list and restore server backups.
    Backup(commands::backup::BackupArgs),
    Clients(commands::clients::ClientsArgs),
    Events(commands::events::EventsArgs),
    Library(commands::library::LibraryArgs),
    MediaTools(commands::media_tools::MediaToolsArgs),
    Playback(commands::playback::PlaybackArgs),
    Plugins(commands::plugins::PluginsArgs),
    Search(commands::search::SearchArgs),
    Users(commands::users::UsersArgs),
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();

    let cli = Cli::parse();
    let command = cli
        .command
        .unwrap_or(Command::Serve(commands::serve::ServeArgs::default()));

    let config = AppConfig::default();
    let command = match command {
        // Serving opens the data itself, because a restore must be put in place first.
        Command::Serve(args) => return commands::serve::run(config, args).await,
        command => command,
    };
    let app = Arc::new(App::connect(config).await?);

    match command {
        Command::Serve(_) => unreachable!("handled above"),
        Command::Backup(args) => commands::backup::run(app.as_ref(), args),
        Command::Db(args) => commands::db::run(app.as_ref(), args),
        Command::Audit(args) => commands::audit::run(app.as_ref(), args),
        Command::Clients(args) => commands::clients::run(app.as_ref(), args),
        Command::Events(args) => commands::events::run(app.as_ref(), args),
        Command::Library(args) => commands::library::run(app.as_ref(), args),
        Command::MediaTools(args) => commands::media_tools::run(app.as_ref(), args),
        Command::Playback(args) => commands::playback::run(app.as_ref(), args),
        Command::Plugins(args) => commands::plugins::run(app.as_ref(), args),
        Command::Search(args) => commands::search::run(app.as_ref(), args),
        Command::Users(args) => commands::users::run(app.as_ref(), args),
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Logs go to stderr so command output on stdout stays machine-readable.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(use_color(
            std::io::stderr().is_terminal(),
            std::env::var_os("NO_COLOR").as_deref(),
        ))
        .try_init();
}

/// Colour codes are only for people watching a terminal: in a file they are noise.
/// Any non-empty `NO_COLOR` turns them off there too (https://no-color.org).
fn use_color(is_terminal: bool, no_color: Option<&OsStr>) -> bool {
    is_terminal && no_color.is_none_or(OsStr::is_empty)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::use_color;

    #[test]
    fn logs_have_color_only_in_a_terminal_that_wants_it() {
        assert!(use_color(true, None));
        assert!(use_color(true, Some(OsStr::new(""))));
        assert!(!use_color(true, Some(OsStr::new("1"))));
        assert!(!use_color(false, None));
        assert!(!use_color(false, Some(OsStr::new(""))));
    }
}
