use std::io::{self, Read};
use std::str::FromStr;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use volt_model::identity::access::{
    AssignableRole, DeviceAction, GlobalEntitlement, LibraryAction, ScopedResourceKind,
    SessionAction,
};
use volt_model::identity::ids::{SessionId, UserId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::user::UserAccount;
use volt_server_core::App;
use volt_server_core::identity::model::{
    CreateUserCommand, GrantGlobalEntitlementCommand, GrantScopedEntitlementCommand,
    ScopedEntitlement,
};

#[derive(Debug, Clone, Args)]
pub struct UsersArgs {
    #[command(subcommand)]
    pub command: UsersCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum UsersCommand {
    BootstrapOwner(BootstrapOwnerArgs),
    List,
    Show(ShowUserArgs),
    Create(CreateUserArgs),
    SetDisplayName(SetDisplayNameArgs),
    SetRole(SetRoleArgs),
    SetDisabled(SetDisabledArgs),
    SetPolicy(SetPolicyArgs),
    SetPassword(SetPasswordArgs),
    /// Recover a forgotten profile PIN locally, without changing its viewing limits.
    ClearPin(FindUserArgs),
    /// Turn off two-step verification for someone who lost their authenticator and recovery codes.
    ClearTwoStep(FindUserArgs),
    GrantGlobal(GrantGlobalArgs),
    GrantScoped(GrantScopedArgs),
    RevokeSession(RevokeSessionArgs),
    RevokeUserSessions(RevokeUserSessionsArgs),
}

#[derive(Debug, Clone, Args)]
pub struct BootstrapOwnerArgs {
    #[arg(long)]
    pub username: String,
    #[arg(long)]
    pub display_name: String,
    #[arg(long, default_value_t = false)]
    pub password_stdin: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ShowUserArgs {
    #[arg(long)]
    pub user_id: String,
}

#[derive(Debug, Clone, Args)]
pub struct CreateUserArgs {
    #[arg(long)]
    pub username: String,
    #[arg(long)]
    pub display_name: String,
    #[arg(long, default_value_t = false)]
    pub password_stdin: bool,
}

#[derive(Debug, Clone, Args)]
pub struct SetDisplayNameArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long)]
    pub display_name: String,
}

#[derive(Debug, Clone, Args)]
pub struct SetRoleArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long)]
    pub role: String,
}

#[derive(Debug, Clone, Args)]
pub struct SetDisabledArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long, action = clap::ArgAction::Set)]
    pub disabled: bool,
}

#[derive(Debug, Clone, Args)]
pub struct SetPolicyArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long, action = clap::ArgAction::Set)]
    pub remote_access_allowed: bool,
    #[arg(long, action = clap::ArgAction::Set)]
    pub playback_allowed: bool,
    #[arg(long, action = clap::ArgAction::Set)]
    pub download_allowed: bool,
    #[arg(long, action = clap::ArgAction::Set)]
    pub transcoding_allowed: bool,
    #[arg(long)]
    pub max_active_sessions: String,
}

/// Names one account, by id or by username.
#[derive(Debug, Clone, Args)]
pub struct FindUserArgs {
    #[arg(
        long,
        required_unless_present = "username",
        conflicts_with = "username"
    )]
    pub user_id: Option<String>,
    /// Finds the account by username instead of its id.
    #[arg(long)]
    pub username: Option<String>,
}

impl FindUserArgs {
    fn find(&self, app: &App) -> Result<UserId> {
        let username = match (&self.user_id, &self.username) {
            (Some(user_id), _) => return Ok(UserId::from_str(user_id)?),
            (None, Some(username)) => username.trim(),
            (None, None) => bail!("pass --username or --user-id"),
        };
        let users = app.users(&app.system_actor())?;
        // An older database can hold names that differ only in case, so an exact match wins.
        let user = users
            .iter()
            .find(|user| user.profile.username == username)
            .or_else(|| {
                users
                    .iter()
                    .find(|user| user.profile.username.eq_ignore_ascii_case(username))
            })
            .ok_or_else(|| anyhow::anyhow!("no user is named '{username}'"))?;
        Ok(user.profile.id)
    }
}

#[derive(Debug, Clone, Args)]
pub struct SetPasswordArgs {
    #[command(flatten)]
    pub user: FindUserArgs,
    #[arg(long, default_value_t = false)]
    pub password_stdin: bool,
}

#[derive(Debug, Clone, Args)]
pub struct GrantGlobalArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long)]
    pub entitlement: String,
}

#[derive(Debug, Clone, Args)]
pub struct GrantScopedArgs {
    #[arg(long)]
    pub user_id: String,
    #[arg(long)]
    pub resource_kind: String,
    #[arg(long)]
    pub resource_id: String,
    #[arg(long)]
    pub entitlement: String,
}

#[derive(Debug, Clone, Args)]
pub struct RevokeSessionArgs {
    #[arg(long)]
    pub session_id: String,
}

#[derive(Debug, Clone, Args)]
pub struct RevokeUserSessionsArgs {
    #[arg(long)]
    pub user_id: String,
}

pub fn run(app: &App, args: UsersArgs) -> Result<()> {
    let system_actor = app.system_actor();
    let action_context = app.cli_action_context();

    match args.command {
        UsersCommand::BootstrapOwner(args) => {
            ensure_password_stdin(args.password_stdin)?;
            let password = read_password_from_stdin()?;
            let user = app.bootstrap_owner_with_action(
                &action_context,
                &args.username,
                &args.display_name,
                &password,
            )?;
            println!("{} {} {}", user.id, user.username, user.display_name);
        }
        UsersCommand::List => {
            for user in app.users(&system_actor)? {
                println!(
                    "{} {} {} {} {}",
                    user.profile.id,
                    user.profile.username,
                    user.profile.display_name,
                    user.profile.role.as_str(),
                    user.profile.disabled
                );
            }
        }
        UsersCommand::Show(args) => {
            let user_id = UserId::from_str(&args.user_id)?;
            let user = app
                .user(&system_actor, user_id)?
                .ok_or_else(|| anyhow::anyhow!("user not found"))?;
            print_user_account(&user);
        }
        UsersCommand::Create(args) => {
            ensure_password_stdin(args.password_stdin)?;
            let password = read_password_from_stdin()?;
            let user = app.create_user_with_action(
                &action_context,
                CreateUserCommand {
                    username: args.username,
                    display_name: args.display_name,
                    password,
                    role: AssignableRole::User,
                },
            )?;
            println!("{} {} {}", user.id, user.username, user.display_name);
        }
        UsersCommand::SetDisplayName(args) => {
            let user = app.set_user_display_name_with_action(
                &action_context,
                &system_actor,
                UserId::from_str(&args.user_id)?,
                &args.display_name,
            )?;
            print_user_account(&user);
        }
        UsersCommand::SetRole(args) => {
            let user = app.set_user_role_with_action(
                &action_context,
                &system_actor,
                UserId::from_str(&args.user_id)?,
                parse_assignable_role(&args.role)?,
            )?;
            print_user_account(&user);
        }
        UsersCommand::SetDisabled(args) => {
            let user = app.set_user_disabled_with_action(
                &action_context,
                &system_actor,
                UserId::from_str(&args.user_id)?,
                args.disabled,
            )?;
            print_user_account(&user);
        }
        UsersCommand::SetPolicy(args) => {
            let user = app.set_user_policy_with_action(
                &action_context,
                &system_actor,
                UserId::from_str(&args.user_id)?,
                UserPolicy {
                    remote_access_allowed: args.remote_access_allowed,
                    playback_allowed: args.playback_allowed,
                    download_allowed: args.download_allowed,
                    transcoding_allowed: args.transcoding_allowed,
                    max_active_sessions: parse_max_active_sessions(&args.max_active_sessions)?,
                },
            )?;
            print_user_account(&user);
        }
        UsersCommand::SetPassword(args) => {
            ensure_password_stdin(args.password_stdin)?;
            let user_id = args.user.find(app)?;
            let password = read_password_from_stdin()?;
            app.set_user_password_with_action(&action_context, &system_actor, user_id, &password)?;
            println!("ok");
        }
        UsersCommand::ClearTwoStep(args) => {
            let user_id = args.find(app)?;
            if app.recover_authenticator_with_action(&action_context, &system_actor, user_id)? {
                println!(
                    "Two-step verification is off. Sign in with your password and set it up again."
                );
            } else {
                println!("Two-step verification was not on for this account.");
            }
        }
        UsersCommand::ClearPin(args) => {
            let user_id = args.find(app)?;
            let settings = app.account_profile_settings(&system_actor, user_id)?;
            app.set_account_profile_with_action(
                &action_context,
                &system_actor,
                user_id,
                settings.age_group,
                volt_server_core::identity::profile::PinChange::Remove,
            )?;
            println!("Account PIN removed. Viewing limits unchanged.");
        }
        UsersCommand::GrantGlobal(args) => {
            app.grant_global_entitlement_with_action(
                &action_context,
                GrantGlobalEntitlementCommand {
                    user_id: UserId::from_str(&args.user_id)?,
                    entitlement: parse_global_entitlement(&args.entitlement)?,
                },
            )?;
            println!("ok");
        }
        UsersCommand::GrantScoped(args) => {
            let resource_kind = parse_resource_kind(&args.resource_kind)?;
            let entitlement = parse_scoped_entitlement(resource_kind, &args.entitlement)?;
            app.grant_scoped_entitlement_with_action(
                &action_context,
                GrantScopedEntitlementCommand {
                    user_id: UserId::from_str(&args.user_id)?,
                    resource_kind,
                    resource_id: args.resource_id,
                    entitlement,
                },
            )?;
            println!("ok");
        }
        UsersCommand::RevokeSession(args) => {
            app.revoke_session_with_action(
                &action_context,
                SessionId::from_str(&args.session_id)?,
            )?;
            println!("ok");
        }
        UsersCommand::RevokeUserSessions(args) => {
            let count = app.revoke_user_sessions_with_action(
                &action_context,
                &system_actor,
                UserId::from_str(&args.user_id)?,
            )?;
            println!("{count}");
        }
    }

    Ok(())
}

fn ensure_password_stdin(password_stdin: bool) -> Result<()> {
    if !password_stdin {
        bail!("this command requires --password-stdin");
    }
    Ok(())
}

fn read_password_from_stdin() -> Result<String> {
    let mut password = String::new();
    io::stdin().read_to_string(&mut password)?;
    let trimmed = password.trim().to_string();
    if trimmed.is_empty() {
        bail!("password cannot be empty");
    }
    Ok(trimmed)
}

fn print_user_account(user: &UserAccount) {
    println!("id: {}", user.profile.id);
    println!("username: {}", user.profile.username);
    println!("display_name: {}", user.profile.display_name);
    println!("role: {}", user.profile.role.as_str());
    println!("disabled: {}", user.profile.disabled);
    println!(
        "remote_access_allowed: {}",
        user.policy.remote_access_allowed
    );
    println!("playback_allowed: {}", user.policy.playback_allowed);
    println!("download_allowed: {}", user.policy.download_allowed);
    println!("transcoding_allowed: {}", user.policy.transcoding_allowed);
    match user.policy.max_active_sessions {
        Some(value) => println!("max_active_sessions: {value}"),
        None => println!("max_active_sessions: unlimited"),
    }
}

fn parse_assignable_role(value: &str) -> Result<AssignableRole> {
    Ok(match value {
        "user" => AssignableRole::User,
        "operator" => AssignableRole::Operator,
        "admin" => AssignableRole::Admin,
        other => bail!("unknown assignable role {other}"),
    })
}

fn parse_max_active_sessions(value: &str) -> Result<Option<u32>> {
    if value == "unlimited" {
        return Ok(None);
    }
    let parsed = value.parse::<u32>()?;
    Ok(Some(parsed))
}

fn parse_global_entitlement(value: &str) -> Result<GlobalEntitlement> {
    Ok(match value {
        "users_read" => GlobalEntitlement::UsersRead,
        "users_manage" => GlobalEntitlement::UsersManage,
        "api_keys_manage" => GlobalEntitlement::ApiKeysManage,
        "library_admin" => GlobalEntitlement::LibraryAdmin,
        "collections_manage_any" => GlobalEntitlement::CollectionsManageAny,
        "sessions_view_any" => GlobalEntitlement::SessionsViewAny,
        "sessions_control_any" => GlobalEntitlement::SessionsControlAny,
        "playback_control_any" => GlobalEntitlement::PlaybackControlAny,
        "devices_view_any" => GlobalEntitlement::DevicesViewAny,
        "devices_manage_any" => GlobalEntitlement::DevicesManageAny,
        "notifications_manage_any" => GlobalEntitlement::NotificationsManageAny,
        "metadata_manage_any" => GlobalEntitlement::MetadataManageAny,
        "artwork_manage_any" => GlobalEntitlement::ArtworkManageAny,
        "subtitles_manage_any" => GlobalEntitlement::SubtitlesManageAny,
        "lyrics_manage_any" => GlobalEntitlement::LyricsManageAny,
        "trickplay_manage_any" => GlobalEntitlement::TrickplayManageAny,
        "plugins_manage" => GlobalEntitlement::PluginsManage,
        "operations_read" => GlobalEntitlement::OperationsRead,
        "operations_manage" => GlobalEntitlement::OperationsManage,
        "backups_manage" => GlobalEntitlement::BackupsManage,
        "server_lifecycle_manage" => GlobalEntitlement::ServerLifecycleManage,
        "library_watch_all" => GlobalEntitlement::LibraryWatchAll,
        other => bail!("unknown global entitlement {other}"),
    })
}

fn parse_resource_kind(value: &str) -> Result<ScopedResourceKind> {
    Ok(match value {
        "library" => ScopedResourceKind::Library,
        "device" => ScopedResourceKind::Device,
        "session" => ScopedResourceKind::Session,
        other => bail!("unknown resource kind {other}"),
    })
}

fn parse_scoped_entitlement(
    resource_kind: ScopedResourceKind,
    value: &str,
) -> Result<ScopedEntitlement> {
    match resource_kind {
        ScopedResourceKind::Library => Ok(ScopedEntitlement::Library(match value {
            "browse" => LibraryAction::Browse,
            "play" => LibraryAction::Play,
            "download" => LibraryAction::Download,
            "metadata_manage" => LibraryAction::MetadataManage,
            "delete_content" => LibraryAction::DeleteContent,
            "manage" => LibraryAction::Manage,
            other => bail!("unknown library entitlement {other}"),
        })),
        ScopedResourceKind::Device => Ok(ScopedEntitlement::Device(match value {
            "use" => DeviceAction::Use,
            "manage" => DeviceAction::Manage,
            other => bail!("unknown device entitlement {other}"),
        })),
        ScopedResourceKind::Session => Ok(ScopedEntitlement::Session(match value {
            "view" => SessionAction::View,
            "control" => SessionAction::Control,
            other => bail!("unknown session entitlement {other}"),
        })),
    }
}
