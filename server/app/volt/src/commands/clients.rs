use std::str::FromStr;

use anyhow::Result;
use clap::{Args, Subcommand};
use uuid::Uuid;
use volt_server_core::App;
use volt_server_core::clients::model::{
    AuthorizedClient, ClientAuthorizationState, ClientSelector,
};

#[derive(Debug, Clone, Args)]
pub struct ClientsArgs {
    #[command(subcommand)]
    pub command: ClientsCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum ClientsCommand {
    /// List authorised, pending and rejected clients.
    List(ListClientsArgs),
    /// Approve a pending client by its pairing code (e.g. K7P-4QX) or id.
    Approve(ClientTargetArgs),
    /// Deny a pending client by its id or pairing code.
    Deny(ClientTargetArgs),
    /// Revoke an approved client and end its sessions.
    Revoke(ClientIdArgs),
}

#[derive(Debug, Clone, Args)]
pub struct ListClientsArgs {
    /// Only show clients waiting for approval.
    #[arg(long, default_value_t = false)]
    pub pending: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ClientTargetArgs {
    /// Client id or pairing code.
    pub target: String,
}

#[derive(Debug, Clone, Args)]
pub struct ClientIdArgs {
    /// Client id.
    pub id: String,
}

pub fn run(app: &App, args: ClientsArgs) -> Result<()> {
    let system_actor = app.system_actor();
    let action_context = app.cli_action_context();

    match args.command {
        ClientsCommand::List(args) => {
            let state = args.pending.then_some(ClientAuthorizationState::Pending);
            let clients = app.authorized_clients(&system_actor, state)?;
            if clients.is_empty() {
                println!("no clients");
            }
            for client in clients {
                print_client(&client);
            }
        }
        ClientsCommand::Approve(args) => {
            let client = app.approve_client_with_action(
                &action_context,
                &system_actor,
                parse_target(&args.target),
            )?;
            print_client(&client);
        }
        ClientsCommand::Deny(args) => {
            let client = app.deny_client_with_action(
                &action_context,
                &system_actor,
                parse_target(&args.target),
            )?;
            print_client(&client);
        }
        ClientsCommand::Revoke(args) => {
            let client = app.revoke_client_with_action(
                &action_context,
                &system_actor,
                ClientSelector::Id(Uuid::from_str(args.id.trim())?),
            )?;
            print_client(&client);
        }
    }

    Ok(())
}

fn parse_target(target: &str) -> ClientSelector {
    match Uuid::from_str(target.trim()) {
        Ok(id) => ClientSelector::Id(id),
        Err(_) => ClientSelector::PairingCode(target.to_string()),
    }
}

fn print_client(client: &AuthorizedClient) {
    println!(
        "{} {} {} {} {} requested_at_ms={} remote={} device={}",
        client.id,
        client.state.as_str(),
        client.pairing_code.as_deref().unwrap_or("-"),
        client.platform,
        client.name,
        client.requested_at.0,
        client.remote_address.as_deref().unwrap_or("-"),
        client.client_device_id,
    );
}
