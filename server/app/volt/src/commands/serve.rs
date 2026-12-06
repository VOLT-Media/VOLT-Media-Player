use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Result;
use clap::Args;
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    #[arg(long)]
    pub listen: Option<SocketAddr>,
}

impl Default for ServeArgs {
    fn default() -> Self {
        Self { listen: None }
    }
}

pub async fn run(app: Arc<App>, listen: SocketAddr) -> Result<()> {
    app.publish_system_event("server.started")?;
    volt_server_api::serve(app, listen).await
}
