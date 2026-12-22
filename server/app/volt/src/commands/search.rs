use anyhow::Result;
use clap::{Args, Subcommand};
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct SearchArgs {
    #[command(subcommand)]
    pub command: SearchCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum SearchCommand {
    /// Empty the search index. Stop the server first; once it is back, run its "Rebuild search" task.
    ResetStore,
}

pub fn run(app: &App, args: SearchArgs) -> Result<()> {
    let actor = app.system_actor();
    match args.command {
        SearchCommand::ResetStore => {
            app.reset_search_store(&actor)?;
            println!(
                "search_store_reset data_dir={} datastore={}",
                app.config().search_data_dir.display(),
                app.datastore().config().safe_database_url()
            );
        }
    }
    Ok(())
}
