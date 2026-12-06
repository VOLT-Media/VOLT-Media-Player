use anyhow::Result;
use clap::Args;
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct DbArgs;

pub fn run(app: &App, _args: DbArgs) -> Result<()> {
    let datastore_config = app.datastore().config();
    println!(
        "datastore_engine={} datastore_source={} database_url={} expected_migration_version={}",
        datastore_config.engine.as_str(),
        datastore_config.source.as_str(),
        datastore_config.safe_database_url(),
        volt_server_core::persistence::migrations::MigrationPlan::default().expected_version
    );
    Ok(())
}
