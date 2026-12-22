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
#[command(about = "Run and look after a VOLT media server")]
#[command(
    after_help = "With no command, volt starts the server, the same as `volt serve`. Commands use this computer's server data directly, without signing in."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the media server and keep it running.
    Serve(commands::serve::ServeArgs),
    /// Show where the server keeps its database and which database version it expects.
    Db(commands::db::DbArgs),
    /// Look through the record of who did what on this server.
    Audit(commands::audit::AuditArgs),
    /// Make, list and restore server backups.
    Backup(commands::backup::BackupArgs),
    /// Approve, deny and remove the apps and devices that connect to this server.
    Clients(commands::clients::ClientsArgs),
    /// Check and trim the history of everything that happened on the server.
    Events(commands::events::EventsArgs),
    /// Add libraries, scan them for files and look up their details. Lists libraries by default.
    Library(commands::library::LibraryArgs),
    /// Check FFmpeg, the tools that read and convert your media files.
    MediaTools(commands::media_tools::MediaToolsArgs),
    /// Clear temporary files left behind by playback.
    Playback(commands::playback::PlaybackArgs),
    /// List the plugins built into this server, not ones you added yourself.
    Plugins(commands::plugins::PluginsArgs),
    /// Reset the search index when search misbehaves.
    Search(commands::search::SearchArgs),
    /// Create accounts, reset passwords and set what each person may do.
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

    use clap::CommandFactory;

    use super::{Cli, use_color};

    #[test]
    fn logs_have_color_only_in_a_terminal_that_wants_it() {
        assert!(use_color(true, None));
        assert!(use_color(true, Some(OsStr::new(""))));
        assert!(!use_color(true, Some(OsStr::new("1"))));
        assert!(!use_color(false, None));
        assert!(!use_color(false, Some(OsStr::new(""))));
    }

    #[test]
    fn every_command_and_argument_is_explained() {
        Cli::command().debug_assert();
        let mut missing = Vec::new();
        find_unexplained(&Cli::command(), "volt", &mut missing);
        assert!(missing.is_empty(), "these have no help text: {missing:#?}");
    }

    fn find_unexplained(command: &clap::Command, path: &str, missing: &mut Vec<String>) {
        if command.get_about().is_none_or(|text| text.to_string().trim().is_empty()) {
            missing.push(path.to_string());
        }
        for argument in command.get_arguments() {
            if argument.get_help().is_none_or(|text| text.to_string().trim().is_empty()) {
                missing.push(format!("{path}: {}", argument.get_id()));
            }
        }
        for subcommand in command.get_subcommands() {
            find_unexplained(subcommand, &format!("{path} {}", subcommand.get_name()), missing);
        }
    }
}
