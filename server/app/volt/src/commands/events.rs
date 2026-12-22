use anyhow::Result;
use clap::{Args, Subcommand};
use volt_server_core::App;
use volt_server_core::retention::service::{
    DEFAULT_EVENT_PRUNE_BATCH_SIZE, default_event_prune_cutoff_ms,
};

#[derive(Debug, Clone, Args)]
pub struct EventsArgs {
    #[command(subcommand)]
    pub command: EventsCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum EventsCommand {
    /// Show how much history is kept, how far back it goes and the database size.
    Stats,
    /// Delete old history for good, including the activity records that go with it.
    Prune(PruneEventsArgs),
}

#[derive(Debug, Clone, Args)]
pub struct PruneEventsArgs {
    /// Delete history older than this time, in milliseconds since 1 January 1970 (UTC). Without it, history older than 90 days goes.
    #[arg(long)]
    pub cutoff_ms: Option<u64>,
    /// How many records to delete at a time. All old records go either way.
    #[arg(long, default_value_t = DEFAULT_EVENT_PRUNE_BATCH_SIZE)]
    pub batch_size: u32,
}

pub fn run(app: &App, args: EventsArgs) -> Result<()> {
    match args.command {
        EventsCommand::Stats => {
            let stats = app.event_log_stats(&app.system_actor())?;
            println!("retained_event_count={}", stats.retained_event_count);
            println!(
                "oldest_retained_sequence={}",
                optional_u64(stats.oldest_retained_sequence)
            );
            println!(
                "oldest_retained_occurred_at_ms={}",
                optional_u64(stats.oldest_retained_occurred_at_ms)
            );
            println!(
                "newest_retained_sequence={}",
                optional_u64(stats.newest_retained_sequence)
            );
            println!(
                "newest_retained_occurred_at_ms={}",
                optional_u64(stats.newest_retained_occurred_at_ms)
            );
            println!("next_live_sequence={}", stats.next_live_sequence);
            println!(
                "database_file_size_bytes={}",
                stats.database_file_size_bytes
            );
        }
        EventsCommand::Prune(args) => {
            let action_context = app.cli_action_context();
            let cutoff_ms = args.cutoff_ms.unwrap_or_else(default_event_prune_cutoff_ms);
            let report = app.prune_event_log_before_with_action(
                &action_context,
                &app.system_actor(),
                cutoff_ms,
                args.batch_size,
            )?;
            println!("cutoff_ms={}", report.cutoff_ms);
            println!("deleted_event_count={}", report.deleted_event_count);
            println!(
                "oldest_retained_sequence={}",
                optional_u64(report.oldest_retained_sequence)
            );
            println!(
                "oldest_retained_occurred_at_ms={}",
                optional_u64(report.oldest_retained_occurred_at_ms)
            );
        }
    }

    Ok(())
}

fn optional_u64(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "null".to_string())
}
