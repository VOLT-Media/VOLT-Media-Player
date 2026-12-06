use anyhow::Result;
use clap::Args;
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct PluginsArgs;

pub fn run(app: &App, _args: PluginsArgs) -> Result<()> {
    for plugin in app.plugin_manifests() {
        println!("{} {} {:?}", plugin.id, plugin.version, plugin.capabilities);
    }
    Ok(())
}
