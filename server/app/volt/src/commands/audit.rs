use std::str::FromStr;

use anyhow::Result;
use clap::{Args, Subcommand};
use uuid::Uuid;
use volt_model::identity::ids::UserId;
use volt_server_core::App;
use volt_server_core::audit::model::{AuditCategory, AuditLogFilter, AuditLogPage, AuditOutcome};

use crate::commands::events::{EventsCommand, PruneEventsArgs, run as run_events};

#[derive(Debug, Clone, Args)]
pub struct AuditArgs {
    #[command(subcommand)]
    pub command: AuditCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum AuditCommand {
    List(ListAuditArgs),
    Prune(PruneAuditArgs),
}

#[derive(Debug, Clone, Args)]
pub struct ListAuditArgs {
    #[arg(long)]
    pub after_ms: Option<u64>,
    #[arg(long)]
    pub before_ms: Option<u64>,
    #[arg(long)]
    pub category: Option<String>,
    #[arg(long)]
    pub outcome: Option<String>,
    #[arg(long)]
    pub actor_user_id: Option<String>,
    #[arg(long)]
    pub resource_kind: Option<String>,
    #[arg(long)]
    pub resource_id: Option<String>,
    #[arg(long)]
    pub correlation_id: Option<String>,
    #[arg(long, default_value_t = 50)]
    pub limit: u32,
}

#[derive(Debug, Clone, Args)]
pub struct PruneAuditArgs {
    #[arg(long)]
    pub cutoff_ms: Option<u64>,
}

pub fn run(app: &App, args: AuditArgs) -> Result<()> {
    match args.command {
        AuditCommand::List(args) => {
            let (entries, total_count) = app.audit_log(
                &app.system_actor(),
                AuditLogFilter {
                    occurred_after_ms: args.after_ms,
                    occurred_before_ms: args.before_ms,
                    category: args
                        .category
                        .as_deref()
                        .map(|value| value.parse::<AuditCategory>())
                        .transpose()?,
                    outcome: args
                        .outcome
                        .as_deref()
                        .map(|value| value.parse::<AuditOutcome>())
                        .transpose()?,
                    origin: None,
                    actor_user_id: args
                        .actor_user_id
                        .map(|value| UserId::from_str(&value))
                        .transpose()?,
                    resource_kind: args.resource_kind,
                    resource_id: args.resource_id,
                    correlation_id: args
                        .correlation_id
                        .map(|value| Uuid::parse_str(&value))
                        .transpose()?,
                    ..AuditLogFilter::default()
                },
                AuditLogPage::new(args.limit, 0)?,
            )?;
            for entry in entries {
                println!(
                    "{} {} {} {} {} {} {}",
                    entry.event_sequence,
                    entry.occurred_at_ms,
                    entry.category.as_str(),
                    entry.action,
                    entry.outcome.as_str(),
                    entry.event_topic,
                    entry.summary_json
                );
            }
            println!("total_count={total_count}");
        }
        AuditCommand::Prune(args) => {
            eprintln!("warning: `volt audit prune` is deprecated; use `volt events prune` instead");
            run_events(
                app,
                crate::commands::events::EventsArgs {
                    command: EventsCommand::Prune(PruneEventsArgs {
                        cutoff_ms: args.cutoff_ms,
                        batch_size:
                            volt_server_core::retention::service::DEFAULT_EVENT_PRUNE_BATCH_SIZE,
                    }),
                },
            )?;
        }
    }

    Ok(())
}
