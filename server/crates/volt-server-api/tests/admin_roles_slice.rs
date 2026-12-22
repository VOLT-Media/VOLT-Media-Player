//! Owner and admin roles: `isOwner`, `createUser`, and the guards on
//! `setUserRole` / `setUserDisabled` (OWNER_PROTECTED, LAST_ADMIN).

use std::sync::Arc;

use anyhow::Result;
use async_graphql::Request;
use serde_json::Value;
use tempfile::tempdir;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::{App, AppConfig};

fn test_app() -> Result<(tempfile::TempDir, Arc<App>, volt_server_api::VoltSchema)> {
    let temp = tempdir()?;
    let mut config = AppConfig::default();
    config.search_data_dir = temp.path().join("search-data");
    config.database_path = temp.path().join("volt.sqlite3");
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    Ok((temp, app, schema))
}

fn create_user(app: &App, username: &str, role: AssignableRole) -> Result<String> {
    Ok(app
        .create_user(CreateUserCommand {
            username: username.to_string(),
            display_name: username.to_uppercase(),
            password: "secret-password".to_string(),
            role,
        })?
        .id
        .to_string())
}

fn actor_for(app: &App, username: &str) -> Result<ActorContext> {
    let payload = app.sign_in(SignInCommand {
        username: username.to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: format!("device-{username}"),
            name: format!("{username} device"),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&payload.access_token, false)
}

async fn run(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    query: &str,
) -> async_graphql::Response {
    schema
        .execute(Request::new(query).data(RequestActor {
            actor: actor.clone(),
        }))
        .await
}

fn data(response: async_graphql::Response) -> Result<Value> {
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    Ok(response.data.into_json()?)
}

fn error_code(response: &async_graphql::Response) -> Result<String> {
    assert!(!response.errors.is_empty(), "expected an error");
    let error = serde_json::to_value(&response.errors[0])?;
    Ok(error["extensions"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn set_role(user_id: &str, role: &str) -> String {
    format!(r#"mutation {{ setUserRole(userId: "{user_id}", role: {role}) {{ id role isOwner }} }}"#)
}

fn set_disabled(user_id: &str, disabled: bool) -> String {
    format!(
        r#"mutation {{ setUserDisabled(userId: "{user_id}", disabled: {disabled}) {{ id disabled }} }}"#
    )
}

#[tokio::test]
async fn the_first_account_is_the_owner_and_is_reported_on_users_and_viewer() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    create_user(&app, "second", AssignableRole::Admin)?;
    create_user(&app, "viewer", AssignableRole::User)?;
    let owner_actor = actor_for(&app, "owner")?;
    let second_actor = actor_for(&app, "second")?;

    let json = data(run(&schema, &owner_actor, "{ users { username role isOwner } viewer { isOwner } }").await)?;
    let users = json["users"].as_array().expect("users");
    let owner_row = users.iter().find(|user| user["username"] == "owner").expect("owner row");
    assert_eq!(owner_row["isOwner"], true);
    assert_eq!(owner_row["role"], "ADMIN");
    assert_eq!(
        users.iter().filter(|user| user["isOwner"] == true).count(),
        1,
        "exactly one owner"
    );
    assert_eq!(json["viewer"]["isOwner"], true);

    let json = data(run(&schema, &second_actor, "{ viewer { isOwner role } }").await)?;
    assert_eq!(json["viewer"]["isOwner"], false);
    assert_eq!(json["viewer"]["role"], "ADMIN");
    assert_eq!(app.owner_user_id()?, Some(owner.id));
    Ok(())
}

#[tokio::test]
async fn admins_promote_and_demote_other_accounts_and_the_change_is_audited() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let viewer_id = create_user(&app, "viewer", AssignableRole::User)?;
    let owner_actor = actor_for(&app, "owner")?;

    let json = data(run(&schema, &owner_actor, &set_role(&viewer_id, "ADMIN")).await)?;
    assert_eq!(json["setUserRole"]["role"], "ADMIN");
    assert_eq!(json["setUserRole"]["isOwner"], false);

    // A promoted admin can demote another (non-owner) admin, including a
    // freshly promoted one, and can manage users.
    let viewer_actor = actor_for(&app, "viewer")?;
    let other_id = create_user(&app, "other", AssignableRole::Admin)?;
    let json = data(run(&schema, &viewer_actor, &set_role(&other_id, "USER")).await)?;
    assert_eq!(json["setUserRole"]["role"], "USER");

    let json = data(run(&schema, &owner_actor, &set_role(&viewer_id, "USER")).await)?;
    assert_eq!(json["setUserRole"]["role"], "USER");

    let audit = data(
        run(
            &schema,
            &owner_actor,
            r#"{ auditLog(filter: { category: IDENTITY, outcome: SUCCEEDED }) { nodes { action summaryJson } } }"#,
        )
        .await,
    )?;
    let role_changes = audit["auditLog"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["action"] == "set_user_role")
        .count();
    assert_eq!(role_changes, 3);
    Ok(())
}

#[tokio::test]
async fn nobody_can_demote_or_disable_the_owner() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let owner_id = owner.id.to_string();
    create_user(&app, "second", AssignableRole::Admin)?;
    let owner_actor = actor_for(&app, "owner")?;
    let second_actor = actor_for(&app, "second")?;

    for (actor, query) in [
        (&second_actor, set_role(&owner_id, "USER")),
        (&second_actor, set_role(&owner_id, "OPERATOR")),
        (&second_actor, set_disabled(&owner_id, true)),
        // Not even the owner themselves.
        (&owner_actor, set_role(&owner_id, "USER")),
        (&owner_actor, set_disabled(&owner_id, true)),
    ] {
        let response = run(&schema, actor, &query).await;
        assert_eq!(error_code(&response)?, "OWNER_PROTECTED", "{query}");
    }

    // Re-affirming the owner's admin role and enabling it are harmless no-ops.
    data(run(&schema, &second_actor, &set_role(&owner_id, "ADMIN")).await)?;
    data(run(&schema, &second_actor, &set_disabled(&owner_id, false)).await)?;

    let json = data(run(&schema, &owner_actor, "{ viewer { role disabled isOwner } }").await)?;
    assert_eq!(json["viewer"]["role"], "ADMIN");
    assert_eq!(json["viewer"]["disabled"], false);
    assert_eq!(json["viewer"]["isOwner"], true);

    let denied = data(
        run(
            &schema,
            &owner_actor,
            r#"{ auditLog(filter: { category: IDENTITY, outcome: DENIED }) { nodes { action resource { kind id } summaryJson } } }"#,
        )
        .await,
    )?;
    let nodes = denied["auditLog"]["nodes"].as_array().expect("nodes");
    assert_eq!(nodes.len(), 5, "{nodes:?}");
    assert!(nodes.iter().all(|node| {
        node["resource"]["id"] == owner_id.as_str()
            && node["summaryJson"]["error_code"] == "OWNER_PROTECTED"
    }));
    Ok(())
}

#[tokio::test]
async fn the_last_enabled_admin_cannot_be_demoted_or_disabled() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    // Legacy data: the owner (first account) is a plain user, so the only admin
    // is protected by the last-admin guard instead.
    create_user(&app, "first", AssignableRole::User)?;
    let admin_id = create_user(&app, "admin", AssignableRole::Admin)?;
    let admin_actor = actor_for(&app, "admin")?;

    let response = run(&schema, &admin_actor, &set_role(&admin_id, "USER")).await;
    assert_eq!(error_code(&response)?, "LAST_ADMIN");
    let response = run(&schema, &admin_actor, &set_disabled(&admin_id, true)).await;
    assert_eq!(error_code(&response)?, "LAST_ADMIN");

    // With a second enabled admin, self-demotion is fine.
    let helper_id = create_user(&app, "helper", AssignableRole::User)?;
    data(run(&schema, &admin_actor, &set_role(&helper_id, "ADMIN")).await)?;
    let json = data(run(&schema, &admin_actor, &set_role(&admin_id, "USER")).await)?;
    assert_eq!(json["setUserRole"]["role"], "USER");
    Ok(())
}

#[tokio::test]
async fn create_user_is_admin_only_and_defaults_to_the_user_role() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    create_user(&app, "viewer", AssignableRole::User)?;
    let owner_actor = actor_for(&app, "owner")?;
    let viewer_actor = actor_for(&app, "viewer")?;

    let json = data(
        run(
            &schema,
            &owner_actor,
            r#"mutation { createUser(input: { username: "kid", displayName: "Kid", password: "secret-password" }) { username displayName role isOwner disabled } }"#,
        )
        .await,
    )?;
    assert_eq!(json["createUser"]["username"], "kid");
    assert_eq!(json["createUser"]["role"], "USER");
    assert_eq!(json["createUser"]["isOwner"], false);

    let json = data(
        run(
            &schema,
            &owner_actor,
            r#"mutation { createUser(input: { username: "partner", displayName: "Partner", password: "secret-password", role: ADMIN }) { role } }"#,
        )
        .await,
    )?;
    assert_eq!(json["createUser"]["role"], "ADMIN");

    let taken = run(
        &schema,
        &owner_actor,
        r#"mutation { createUser(input: { username: "kid", displayName: "Kid", password: "secret-password" }) { id } }"#,
    )
    .await;
    assert_eq!(error_code(&taken)?, "USERNAME_TAKEN");

    let denied = run(
        &schema,
        &viewer_actor,
        r#"mutation { createUser(input: { username: "sneaky", displayName: "Sneaky", password: "secret-password" }) { id } }"#,
    )
    .await;
    assert!(!denied.errors.is_empty());
    let denied = run(&schema, &viewer_actor, &set_role(&app.owner_user_id()?.expect("owner").to_string(), "USER")).await;
    assert!(!denied.errors.is_empty());

    let audit = data(
        run(
            &schema,
            &owner_actor,
            r#"{ auditLog(filter: { category: IDENTITY, outcome: SUCCEEDED }) { nodes { action actor { userId } } } }"#,
        )
        .await,
    )?;
    let created = audit["auditLog"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| node["action"] == "create_user" && !node["actor"]["userId"].is_null())
        .count();
    assert_eq!(created, 2, "createUser is audited against the admin who ran it");
    Ok(())
}

#[tokio::test]
async fn only_the_owner_manages_api_keys_and_the_owner_policy() -> Result<()> {
    let (_temp, app, _schema) = test_app()?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    create_user(&app, "second", AssignableRole::Admin)?;
    let admin = actor_for(&app, "second")?;
    let owner_actor = actor_for(&app, "owner")?;

    // API keys act with server authority, so a non-owner admin cannot see or mint them.
    assert!(app.api_keys(&admin).is_err());
    assert!(app.create_api_key(&admin, "scripts").is_err());
    let key = app.create_api_key(&owner_actor, "scripts")?;
    assert_eq!(app.api_keys(&owner_actor)?.len(), 1);
    assert!(app.delete_api_key(&admin, &key.access_token).is_err());

    // Nobody else can lock the owner out through the session limit.
    let lockout = volt_model::identity::policy::UserPolicy {
        max_active_sessions: Some(0),
        ..Default::default()
    };
    assert!(app.set_user_policy(&admin, owner.id, lockout.clone()).is_err());
    assert!(app.set_user_policy(&owner_actor, owner.id, lockout).is_err());
    Ok(())
}

#[tokio::test]
async fn only_the_owner_can_see_or_change_remote_access() -> Result<()> {
    let (_temp, app, schema) = test_app()?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    create_user(&app, "second", AssignableRole::Admin)?;
    let owner = actor_for(&app, "owner")?;
    let admin = actor_for(&app, "second")?;

    let turn_off = "mutation { configureRemoteAccess(input: { mode: OFF }) }";
    for query in ["{ remoteAccess }", turn_off, "mutation { testRemoteAccess }"] {
        assert!(!run(&schema, &admin, query).await.errors.is_empty(), "{query}");
    }
    let json = data(run(&schema, &owner, "{ remoteAccess }").await)?;
    assert_eq!(json["remoteAccess"]["state"], "off");
    let json = data(run(&schema, &owner, turn_off).await)?;
    assert_eq!(json["configureRemoteAccess"]["mode"], "off");

    let home_address = r#"mutation { configureRemoteAccess(input: { mode: PROXY, address: "192.168.1.5" }) }"#;
    let refused = run(&schema, &owner, home_address).await;
    assert!(refused.errors[0].message.contains("only works inside your home"));
    Ok(())
}
