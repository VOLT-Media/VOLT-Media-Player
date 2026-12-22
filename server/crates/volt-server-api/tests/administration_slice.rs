//! Server settings: library sharing, account removal, server name and links, API keys.

use std::sync::Arc;

use anyhow::Result;
use async_graphql::{Request, Variables};
use serde_json::{Value, json};
use tempfile::tempdir;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

const PASSWORD: &str = "secret-password";

struct Server {
    temp: tempfile::TempDir,
    app: Arc<App>,
    schema: volt_server_api::VoltSchema,
}

impl Server {
    fn new() -> Result<Self> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.search_data_dir = temp.path().join("search-data");
        config.database_path = temp.path().join("volt.sqlite3");
        let app = Arc::new(App::new(config)?);
        let schema = build_schema(app.clone());
        app.bootstrap_owner("owner", "Owner", PASSWORD)?;
        Ok(Self { temp, app, schema })
    }

    fn library(&self, name: &str) -> Result<String> {
        let path = self.temp.path().join(name);
        std::fs::create_dir_all(&path)?;
        Ok(self
            .app
            .add_library_root(
                &self.app.system_actor(),
                AddLibraryRoot {
                    name: name.to_string(),
                    path: path.to_string_lossy().into_owned(),
                    collection_type: Some("movies".to_string()),
                },
            )?
            .id
            .to_string())
    }

    fn actor(&self, username: &str) -> Result<ActorContext> {
        let session = self.app.sign_in(SignInCommand {
            username: username.to_string(),
            password: PASSWORD.to_string(),
            device: DeviceRegistration {
                client_device_id: format!("device-{username}"),
                name: "Test".to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })?;
        self.app
            .authenticate_access_token(&session.access_token, false)
    }

    async fn run(
        &self,
        actor: &ActorContext,
        query: &str,
        variables: Value,
    ) -> async_graphql::Response {
        self.schema
            .execute(
                Request::new(query)
                    .variables(Variables::from_json(variables))
                    .data(RequestActor {
                        actor: actor.clone(),
                    }),
            )
            .await
    }

    async fn ok(&self, actor: &ActorContext, query: &str, variables: Value) -> Result<Value> {
        let response = self.run(actor, query, variables).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        Ok(response.data.into_json()?)
    }

    async fn refused(&self, actor: &ActorContext, query: &str, variables: Value) -> String {
        let response = self.run(actor, query, variables).await;
        assert!(
            !response.errors.is_empty(),
            "expected {query} to be refused"
        );
        response.errors[0].message.clone()
    }
}

const CREATE: &str = "mutation($input: CreateUserInput!) { createUser(input: $input) { id libraryAccess { allLibraries libraryIds } } }";
const SET_ACCESS: &str = "mutation($id: String!, $access: UserLibraryAccessInput!) { setUserLibraryAccess(userId: $id, access: $access) { allLibraries libraryIds } }";

fn visible(server: &Server, username: &str) -> Result<Vec<String>> {
    let mut names: Vec<_> = server
        .app
        .library_roots(&server.actor(username)?)?
        .into_iter()
        .map(|root| root.name)
        .collect();
    names.sort();
    Ok(names)
}

#[tokio::test]
async fn new_people_can_watch_everything_unless_the_admin_picks_libraries() -> Result<()> {
    let server = Server::new()?;
    let owner = server.actor("owner")?;
    let films = server.library("Films")?;
    server.library("Private")?;

    let input =
        json!({ "input": { "username": "sam", "displayName": "Sam", "password": PASSWORD } });
    let sam = server.ok(&owner, CREATE, input).await?;
    assert_eq!(sam["createUser"]["libraryAccess"]["allLibraries"], true);
    assert_eq!(visible(&server, "sam")?, ["Films", "Private"]);

    let input = json!({ "input": { "username": "kid", "displayName": "Kid", "password": PASSWORD,
        "libraryAccess": { "allLibraries": false, "libraryIds": [films] } } });
    let kid = server.ok(&owner, CREATE, input).await?;
    let kid_id = kid["createUser"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        kid["createUser"]["libraryAccess"]["libraryIds"],
        json!([films])
    );
    assert_eq!(visible(&server, "kid")?, ["Films"]);

    // Libraries added later reach people with full access only.
    server.library("Later")?;
    assert_eq!(visible(&server, "sam")?, ["Films", "Later", "Private"]);
    assert_eq!(visible(&server, "kid")?, ["Films"]);

    server
        .ok(
            &owner,
            SET_ACCESS,
            json!({ "id": kid_id, "access": { "allLibraries": false } }),
        )
        .await?;
    assert!(visible(&server, "kid")?.is_empty());
    server
        .ok(
            &owner,
            SET_ACCESS,
            json!({ "id": kid_id, "access": { "allLibraries": true } }),
        )
        .await?;
    assert_eq!(visible(&server, "kid")?.len(), 3);
    Ok(())
}

#[tokio::test]
async fn library_sharing_needs_permission_and_real_libraries() -> Result<()> {
    let server = Server::new()?;
    let owner = server.actor("owner")?;
    let input =
        json!({ "input": { "username": "sam", "displayName": "Sam", "password": PASSWORD } });
    let sam = server.ok(&owner, CREATE, input).await?["createUser"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sam_actor = server.actor("sam")?;
    let everything = json!({ "id": sam, "access": { "allLibraries": true } });
    server.refused(&sam_actor, SET_ACCESS, everything).await;
    server
        .refused(
            &sam_actor,
            "query($id: String!) { userLibraryAccess(userId: $id) { allLibraries } }",
            json!({ "id": sam }),
        )
        .await;

    let unknown =
        json!({ "allLibraries": false, "libraryIds": ["00000000-0000-4000-8000-000000000000"] });
    server
        .refused(&owner, SET_ACCESS, json!({ "id": sam, "access": unknown }))
        .await;
    let input = json!({ "input": { "username": "ghost", "displayName": "Ghost", "password": PASSWORD, "libraryAccess": unknown } });
    server.refused(&owner, CREATE, input).await;
    assert!(
        server.actor("ghost").is_err(),
        "a refused choice must not leave an account behind"
    );

    let owner_id = server.app.owner_user_id()?.unwrap().to_string();
    let message = server
        .refused(
            &owner,
            SET_ACCESS,
            json!({ "id": owner_id, "access": { "allLibraries": false } }),
        )
        .await;
    assert!(message.contains("Administrators"), "{message}");
    Ok(())
}

#[tokio::test]
async fn accounts_can_be_removed_but_never_the_owner() -> Result<()> {
    let server = Server::new()?;
    let owner = server.actor("owner")?;
    let sam = server.app.create_user(CreateUserCommand {
        username: "sam".to_string(),
        display_name: "Sam".to_string(),
        password: PASSWORD.to_string(),
        role: AssignableRole::User,
    })?;
    let sam_actor = server.actor("sam")?;
    let owner_id = server.app.owner_user_id()?.unwrap().to_string();
    const DELETE: &str = "mutation($id: String!) { deleteUser(userId: $id) }";
    server
        .refused(&sam_actor, DELETE, json!({ "id": owner_id }))
        .await;
    server
        .refused(&owner, DELETE, json!({ "id": owner_id }))
        .await;
    assert_eq!(
        server
            .ok(&owner, DELETE, json!({ "id": sam.id.to_string() }))
            .await?["deleteUser"],
        true
    );
    assert!(server.actor("sam").is_err());
    assert_eq!(
        server
            .ok(&owner, DELETE, json!({ "id": sam.id.to_string() }))
            .await?["deleteUser"],
        false
    );
    Ok(())
}

#[tokio::test]
async fn the_guided_setup_remembers_where_an_administrator_stopped() -> Result<()> {
    let server = Server::new()?;
    let owner = server.actor("owner")?;
    server.app.create_user(CreateUserCommand {
        username: "sam".to_string(),
        display_name: "Sam".to_string(),
        password: PASSWORD.to_string(),
        role: AssignableRole::User,
    })?;
    let sam = server.actor("sam")?;

    const READ: &str = "{ setupGuide { started finished visited } }";
    const SAVE: &str = "mutation($visited: SetupStep, $finished: Boolean) { updateSetupGuide(visited: $visited, finished: $finished) { started finished visited } }";
    assert_eq!(
        server.ok(&owner, READ, json!({})).await?["setupGuide"],
        json!({ "started": false, "finished": false, "visited": [] })
    );
    // Opening it counts as starting, so nobody is sent back to it unasked.
    server.ok(&owner, SAVE, json!({})).await?;
    for step in ["LIBRARIES", "NAME", "LIBRARIES"] {
        server.ok(&owner, SAVE, json!({ "visited": step })).await?;
    }
    server.ok(&owner, SAVE, json!({ "finished": true })).await?;
    assert_eq!(
        server.ok(&owner, READ, json!({})).await?["setupGuide"],
        json!({ "started": true, "finished": true, "visited": ["NAME", "LIBRARIES"] })
    );

    server.refused(&sam, READ, json!({})).await;
    server.refused(&sam, SAVE, json!({ "finished": false })).await;
    assert!(
        server
            .app
            .configuration_override(&sam, "volt-setup-guide")
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn server_name_links_and_api_keys_are_kept_for_administrators() -> Result<()> {
    let server = Server::new()?;
    let owner = server.actor("owner")?;
    server.app.create_user(CreateUserCommand {
        username: "sam".to_string(),
        display_name: "Sam".to_string(),
        password: PASSWORD.to_string(),
        role: AssignableRole::User,
    })?;
    let sam = server.actor("sam")?;

    const RENAME: &str = "mutation($name: String!) { setServerName(name: $name) }";
    assert_eq!(
        server
            .ok(&owner, RENAME, json!({ "name": " Living room " }))
            .await?["setServerName"],
        "Living room"
    );
    server
        .refused(&owner, RENAME, json!({ "name": "  " }))
        .await;
    server
        .refused(&sam, RENAME, json!({ "name": "Mine" }))
        .await;

    const SAVE: &str =
        "mutation($links: [ServerLinkInput!]!) { saveServerLinks(links: $links) { name url } }";
    let links = json!({ "links": [{ "name": "Cabin", "url": "10.0.0.5:7070/admin" }] });
    let saved = server.ok(&owner, SAVE, links.clone()).await?;
    assert_eq!(
        saved["saveServerLinks"],
        json!([{ "name": "Cabin", "url": "http://10.0.0.5:7070" }])
    );
    assert_eq!(
        server
            .ok(&owner, "{ serverLinks { name url } }", json!({}))
            .await?["serverLinks"],
        saved["saveServerLinks"]
    );
    server
        .refused(&sam, "{ serverLinks { url } }", json!({}))
        .await;
    server.refused(&sam, SAVE, links).await;
    assert!(
        server
            .app
            .configuration_override(&sam, "volt-server-links")
            .is_err()
    );
    let twice = json!({ "links": [{ "name": "A", "url": "http://nas" }, { "name": "B", "url": "http://nas/" }] });
    server.refused(&owner, SAVE, twice).await;

    let created = server
        .ok(
            &owner,
            "mutation { createApiKey(appName: \"Requests\") { accessToken key { id hint } } }",
            json!({}),
        )
        .await?;
    let token = created["createApiKey"]["accessToken"].as_str().unwrap();
    assert!(token.ends_with(created["createApiKey"]["key"]["hint"].as_str().unwrap()));
    server.refused(&sam, "{ apiKeys { id } }", json!({})).await;
    let id = created["createApiKey"]["key"]["id"].clone();
    server
        .ok(
            &owner,
            "mutation($id: String!) { revokeApiKey(id: $id) }",
            json!({ "id": id }),
        )
        .await?;
    assert_eq!(
        server.ok(&owner, "{ apiKeys { id } }", json!({})).await?["apiKeys"],
        json!([])
    );

    let statistics = server
        .ok(
            &owner,
            "{ playStatistics(days: 7, utcOffsetMinutes: 60) }",
            json!({}),
        )
        .await?;
    assert_eq!(
        statistics["playStatistics"]["days"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    server.refused(&sam, "{ playStatistics }", json!({})).await;
    server
        .refused(&owner, "{ playStatistics(days: 0) }", json!({}))
        .await;
    Ok(())
}
