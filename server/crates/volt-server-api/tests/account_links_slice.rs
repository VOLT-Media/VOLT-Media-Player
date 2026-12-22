//! Invitation and password reset links, driven over HTTP the way a new person's
//! browser drives them: from another computer, with no approved client.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Result;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::Request;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, SET_COOKIE};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::{AssignableRole, GlobalEntitlement};
use volt_server_api::build_router;
use volt_server_core::audit::model::ActionContext;
use volt_server_core::identity::model::{
    CreateUserCommand, GrantGlobalEntitlementCommand, IdentityAuthError,
};
use volt_server_core::identity::profile::{AgeGroup, PinChange};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

const HOME: [u8; 4] = [192, 168, 1, 40];
const INTERNET: [u8; 4] = [203, 0, 113, 9];

const PREVIEW: &str =
    "query Link($token:String!){accountLink(token:$token){kind serverName createdBy username}}";
const CREATE_INVITE: &str = "mutation Invite($input:CreateInviteInput!){createInvite(input:$input){token link{id usedCount maxUses allLibraries libraryIds}}}";
const ACCEPT: &str = "mutation Accept($input:AcceptInviteInput!){acceptInviteBrowser(input:$input){viewer{id username displayName role} accessToken}}";
const CREATE_RESET: &str =
    "mutation Reset($user:String!){createPasswordResetLink(userId:$user){token link{id userId}}}";
const USE_RESET: &str = "mutation Use($token:String!,$newPassword:String!,$device:DeviceRegistrationInput!){resetPasswordWithLink(token:$token,newPassword:$newPassword,device:$device)}";
const SIGN_IN: &str = "mutation SignIn($input:SignInInput!){signInBrowser(input:$input){viewer{username} accessToken}}";

struct Reply {
    body: Value,
    cookies: Vec<String>,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["errors"][0]["extensions"]["code"]
            .as_str()
            .unwrap_or_default()
    }

    fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .filter_map(|cookie| cookie.split(';').next())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

struct Server {
    app: Arc<App>,
    router: axum::Router,
    owner: String,
    owner_client: String,
    libraries: Vec<String>,
    _root: tempfile::TempDir,
}

impl Server {
    fn new() -> Result<Self> {
        let root = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = root.path().join("volt.sqlite3");
        config.search_data_dir = root.path().join("search-data");
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Dana Owner", "secret-password")?;
        let mut libraries = Vec::new();
        for name in ["Films", "Kids"] {
            let path = root.path().join(name);
            std::fs::create_dir_all(&path)?;
            libraries.push(
                app.add_library_root(
                    &app.system_actor(),
                    AddLibraryRoot {
                        name: name.to_string(),
                        path: path.display().to_string(),
                        collection_type: None,
                    },
                )?
                .id
                .to_string(),
            );
        }
        let owner = support::owner_access_token(&app, "owner-laptop")?;
        let owner_client = support::approved_client_token(&app)?;
        Ok(Self {
            router: build_router(app.clone()),
            app,
            owner,
            owner_client,
            libraries,
            _root: root,
        })
    }

    async fn send(
        &self,
        peer: [u8; 4],
        headers: &[(&str, &str)],
        query: &str,
        variables: Value,
    ) -> Result<Reply> {
        let mut request = Request::builder()
            .method("POST")
            .uri("/graphql")
            .header(CONTENT_TYPE, "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = self
            .router
            .clone()
            .layer(MockConnectInfo(SocketAddr::from((peer, 4800))))
            .oneshot(request.body(Body::from(
                json!({ "query": query, "variables": variables }).to_string(),
            ))?)
            .await?;
        let cookies = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect();
        let body = serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
        Ok(Reply { body, cookies })
    }

    async fn as_owner(&self, query: &str, variables: Value) -> Result<Reply> {
        let bearer = format!("Bearer {}", self.owner);
        self.send(
            [127, 0, 0, 1],
            &[
                (AUTHORIZATION.as_str(), &bearer),
                ("x-volt-client", &self.owner_client),
            ],
            query,
            variables,
        )
        .await
    }

    async fn invite(&self, input: Value) -> Result<String> {
        let reply = self
            .as_owner(CREATE_INVITE, json!({ "input": input }))
            .await?;
        Ok(reply.body["data"]["createInvite"]["token"]
            .as_str()
            .unwrap_or_else(|| panic!("no invite: {}", reply.body))
            .to_string())
    }

    async fn accept(&self, token: &str, username: &str, device: &str) -> Result<Reply> {
        self.send(HOME, &[], ACCEPT, accept_variables(token, username, device))
            .await
    }

    fn create_user(&self, username: &str, role: AssignableRole) -> Result<String> {
        Ok(self
            .app
            .create_user(CreateUserCommand {
                username: username.to_string(),
                display_name: username.to_string(),
                password: "first-password".to_string(),
                role,
            })?
            .id
            .to_string())
    }
}

fn device(id: &str) -> Value {
    json!({ "clientDeviceId": id, "name": "Volt on Chrome", "platform": "web" })
}

fn accept_variables(token: &str, username: &str, device_id: &str) -> Value {
    json!({ "input": {
        "token": token,
        "username": username,
        "displayName": "",
        "password": "a-new-password",
        "device": device(device_id),
    }})
}

#[tokio::test]
async fn an_invite_creates_an_account_with_its_libraries_on_an_unapproved_device() -> Result<()> {
    let server = Server::new()?;
    let token = server
        .invite(json!({ "label": "Sam", "libraryIds": [server.libraries[0]] }))
        .await?;

    let preview = server
        .send(HOME, &[], PREVIEW, json!({ "token": token }))
        .await?;
    let link = &preview.body["data"]["accountLink"];
    assert_eq!(link["kind"], "INVITE", "{}", preview.body);
    assert_eq!(link["createdBy"], "Dana Owner");
    assert_eq!(link["username"], Value::Null);

    let joined = server.accept(&token, "sam", "sam-phone").await?;
    let session = &joined.body["data"]["acceptInviteBrowser"];
    assert_eq!(session["viewer"]["username"], "sam", "{}", joined.body);
    assert_eq!(session["viewer"]["displayName"], "sam");
    assert_eq!(session["viewer"]["role"], "USER");
    assert!(joined.cookie_header().contains("volt_client="));
    assert!(joined.cookie_header().contains("volt_refresh_token="));

    let bearer = format!("Bearer {}", session["accessToken"].as_str().unwrap());
    let cookies = joined.cookie_header();
    let libraries = server
        .send(
            HOME,
            &[
                (AUTHORIZATION.as_str(), &bearer),
                (COOKIE.as_str(), &cookies),
            ],
            "{libraryRoots{id name}}",
            json!({}),
        )
        .await?;
    assert_eq!(
        libraries.body["data"]["libraryRoots"],
        json!([{ "id": server.libraries[0], "name": "Films" }]),
        "{}",
        libraries.body
    );

    // One use was allowed, so the link is spent.
    let again = server.accept(&token, "alex", "alex-phone").await?;
    assert_eq!(again.code(), "ACCOUNT_LINK_UNAVAILABLE", "{}", again.body);
    let preview = server
        .send(HOME, &[], PREVIEW, json!({ "token": token }))
        .await?;
    assert_eq!(preview.body["data"]["accountLink"], Value::Null);
    Ok(())
}

#[tokio::test]
async fn mistakes_do_not_spend_an_invite_or_approve_the_device() -> Result<()> {
    let server = Server::new()?;
    let token = server.invite(json!({ "allLibraries": true })).await?;

    // Names that differ only in letter case would be confused at sign-in.
    let taken = server.accept(&token, "Owner", "sam-phone").await?;
    assert_eq!(taken.code(), "USERNAME_TAKEN", "{}", taken.body);
    let mut short = accept_variables(&token, "sam", "sam-phone");
    short["input"]["password"] = json!("short");
    let short = server.send(HOME, &[], ACCEPT, short).await?;
    assert_eq!(short.code(), "PASSWORD_TOO_SHORT", "{}", short.body);
    assert!(short.cookies.is_empty());
    let mut common = accept_variables(&token, "sam", "sam-phone");
    common["input"]["password"] = json!("12345678");
    let common = server.send(HOME, &[], ACCEPT, common).await?;
    assert_eq!(common.code(), "PASSWORD_TOO_COMMON", "{}", common.body);
    assert!(server.app.client_for_device_id("sam-phone")?.is_none());

    let joined = server.accept(&token, "sam", "sam-phone").await?;
    assert!(joined.body["errors"].is_null(), "{}", joined.body);
    Ok(())
}

#[tokio::test]
async fn invites_stop_working_when_deleted_or_when_their_creator_loses_the_right() -> Result<()> {
    let server = Server::new()?;
    let created = server
        .as_owner(
            CREATE_INVITE,
            json!({ "input": { "allLibraries": true, "maxUses": 3 } }),
        )
        .await?;
    let created = &created.body["data"]["createInvite"];
    let deleted = server
        .as_owner(
            "mutation Delete($id:String!){deleteAccountLink(id:$id)}",
            json!({ "id": created["link"]["id"] }),
        )
        .await?;
    assert_eq!(deleted.body["data"]["deleteAccountLink"], true);
    let gone = server
        .accept(created["token"].as_str().unwrap(), "sam", "sam-phone")
        .await?;
    assert_eq!(gone.code(), "ACCOUNT_LINK_UNAVAILABLE");

    let helper_id = server.create_user("helper", AssignableRole::Admin)?;
    let helper = sign_in(&server, [127, 0, 0, 1], "helper", "first-password").await?;
    let bearer = format!("Bearer {}", access_token(&helper));
    let invite = server
        .send(
            [127, 0, 0, 1],
            &[
                (AUTHORIZATION.as_str(), &bearer),
                ("x-volt-client", &server.owner_client),
            ],
            CREATE_INVITE,
            json!({ "input": { "allLibraries": true } }),
        )
        .await?;
    let token = invite.body["data"]["createInvite"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    server.app.set_user_role(
        &server.app.system_actor(),
        helper_id.parse()?,
        AssignableRole::User,
    )?;
    let demoted = server.accept(&token, "sam", "sam-phone").await?;
    assert_eq!(demoted.code(), "ACCOUNT_LINK_UNAVAILABLE");
    Ok(())
}

#[tokio::test]
async fn only_user_managers_can_make_links_and_only_for_libraries_they_can_open() -> Result<()> {
    let server = Server::new()?;
    server.create_user("viewer", AssignableRole::User)?;
    let manager_id = server.create_user("manager", AssignableRole::User)?;
    server
        .app
        .grant_global_entitlement(GrantGlobalEntitlementCommand {
            user_id: manager_id.parse()?,
            entitlement: GlobalEntitlement::UsersManage,
        })?;
    let admin_id = server.create_user("admin", AssignableRole::Admin)?;
    for (username, input, code) in [
        ("viewer", json!({ "allLibraries": true }), ""),
        ("manager", json!({ "allLibraries": true }), "FORBIDDEN"),
        (
            "manager",
            json!({ "libraryIds": [server.libraries[0]] }),
            "FORBIDDEN",
        ),
        ("manager", json!({}), "BAD_USER_INPUT"),
    ] {
        let session = sign_in(&server, [127, 0, 0, 1], username, "first-password").await?;
        let bearer = format!("Bearer {}", access_token(&session));
        let headers = [
            (AUTHORIZATION.as_str(), bearer.as_str()),
            ("x-volt-client", server.owner_client.as_str()),
        ];
        let reply = server
            .send(
                [127, 0, 0, 1],
                &headers,
                CREATE_INVITE,
                json!({ "input": input }),
            )
            .await?;
        assert!(
            reply.body["errors"].is_array(),
            "{username}: {}",
            reply.body
        );
        assert_eq!(reply.code(), code, "{username}: {}", reply.body);
        // Nor may a user manager take over an administrator's account.
        let reset = server
            .send(
                [127, 0, 0, 1],
                &headers,
                CREATE_RESET,
                json!({ "user": admin_id }),
            )
            .await?;
        assert!(
            reset.body["errors"].is_array(),
            "{username}: {}",
            reset.body
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_reset_link_sets_a_new_password_once_and_ends_other_sessions() -> Result<()> {
    let server = Server::new()?;
    let user_id = server.create_user("sam", AssignableRole::User)?;
    let old = sign_in(&server, [127, 0, 0, 1], "sam", "first-password").await?;

    let stale = reset_token(&server, &user_id).await?;
    let token = reset_token(&server, &user_id).await?;
    let use_link = |token: &str, password: &str| json!({ "token": token, "newPassword": password, "device": device("sam-laptop") });
    let replaced = server
        .send(HOME, &[], USE_RESET, use_link(&stale, "brand-new-password"))
        .await?;
    assert_eq!(
        replaced.code(),
        "ACCOUNT_LINK_UNAVAILABLE",
        "{}",
        replaced.body
    );

    let preview = server
        .send(HOME, &[], PREVIEW, json!({ "token": token }))
        .await?;
    assert_eq!(
        preview.body["data"]["accountLink"]["kind"],
        "PASSWORD_RESET"
    );
    assert_eq!(preview.body["data"]["accountLink"]["username"], "sam");
    // An invite cannot be accepted with a reset link.
    let wrong_kind = server.accept(&token, "alex", "alex-phone").await?;
    assert_eq!(wrong_kind.code(), "ACCOUNT_LINK_UNAVAILABLE");

    // A password that is refused does not use up the link or approve the device.
    let common = server
        .send(HOME, &[], USE_RESET, use_link(&token, "Password1"))
        .await?;
    assert_eq!(common.code(), "PASSWORD_TOO_COMMON", "{}", common.body);
    assert!(server.app.client_for_device_id("sam-laptop")?.is_none());

    let reset = server
        .send(HOME, &[], USE_RESET, use_link(&token, "brand-new-password"))
        .await?;
    assert_eq!(
        reset.body["data"]["resetPasswordWithLink"], "sam",
        "{}",
        reset.body
    );
    assert!(
        server
            .app
            .authenticate_access_token(&access_token(&old), false)
            .is_err()
    );
    // The device the link approved can sign in, and capitals do not matter.
    let cookies = reset.cookie_header();
    let signed_in = server
        .send(
            HOME,
            &[(COOKIE.as_str(), &cookies)],
            SIGN_IN,
            sign_in_variables("Sam", "brand-new-password"),
        )
        .await?;
    assert_eq!(
        signed_in.body["data"]["signInBrowser"]["viewer"]["username"], "sam",
        "{}",
        signed_in.body
    );
    let reused = server
        .send(HOME, &[], USE_RESET, use_link(&token, "another-password"))
        .await?;
    assert_eq!(reused.code(), "ACCOUNT_LINK_UNAVAILABLE");

    let owner_id = server.app.owner_user_id()?.unwrap().to_string();
    let own = server
        .as_owner(CREATE_RESET, json!({ "user": owner_id }))
        .await?;
    assert!(own.body["errors"].is_array(), "{}", own.body);
    Ok(())
}

#[tokio::test]
async fn a_denied_device_is_not_let_in_by_a_link() -> Result<()> {
    let server = Server::new()?;
    let requested = server
        .send(
            HOME,
            &[],
            "mutation Ask($input:ClientAuthorizationInput!){requestClientAuthorization(input:$input){state}}",
            json!({ "input": device("blocked-tablet") }),
        )
        .await?;
    let cookies = requested.cookie_header();
    let client = server.app.client_for_device_id("blocked-tablet")?.unwrap();
    let denied = server
        .as_owner(
            "mutation Deny($id:String!){denyClient(id:$id){state}}",
            json!({ "id": client.id.to_string() }),
        )
        .await?;
    assert_eq!(
        denied.body["data"]["denyClient"]["state"], "DENIED",
        "{}",
        denied.body
    );
    let token = server.invite(json!({ "allLibraries": true })).await?;
    let blocked = server
        .send(
            HOME,
            &[(COOKIE.as_str(), &cookies)],
            ACCEPT,
            accept_variables(&token, "sam", "blocked-tablet"),
        )
        .await?;
    assert_eq!(blocked.code(), "DEVICE_BLOCKED", "{}", blocked.body);
    Ok(())
}

#[tokio::test]
async fn the_home_network_does_not_count_as_remote_access() -> Result<()> {
    let server = Server::new()?;
    let user_id = server.create_user("sam", AssignableRole::User)?;
    let mut policy = volt_model::identity::policy::UserPolicy::default();
    policy.remote_access_allowed = false;
    server
        .app
        .set_user_policy(&server.app.system_actor(), user_id.parse()?, policy)?;

    let at_home = sign_in(&server, HOME, "sam", "first-password").await?;
    assert!(at_home.body["errors"].is_null(), "{}", at_home.body);
    let away = sign_in(&server, INTERNET, "sam", "first-password").await?;
    assert_eq!(
        away.body["errors"][0]["message"],
        IdentityAuthError::RemoteAccessDenied.to_string()
    );
    // A proxy on the home network does not make its internet visitors local.
    let forwarded = server
        .send(
            HOME,
            &[
                ("x-volt-client", &server.owner_client),
                ("x-forwarded-for", "203.0.113.9"),
            ],
            SIGN_IN,
            sign_in_variables("sam", "first-password"),
        )
        .await?;
    assert_eq!(
        forwarded.body["errors"][0]["message"],
        IdentityAuthError::RemoteAccessDenied.to_string()
    );
    Ok(())
}

#[tokio::test]
async fn guessing_through_the_required_password_change_is_limited() -> Result<()> {
    let server = Server::new()?;
    server.create_user("sam", AssignableRole::User)?;
    let guess = |password: &str| {
        server
            .app
            .complete_required_password_change(
                &server.app.system_action_context(),
                "sam",
                password,
                "next-password",
                None,
                false,
            )
            .unwrap_err()
            .to_string()
    };
    for _ in 0..10 {
        assert_eq!(
            guess("wrong"),
            IdentityAuthError::InvalidCredentials.to_string()
        );
    }
    assert!(guess("first-password").contains("Too many failed"));
    Ok(())
}

async fn reset_token(server: &Server, user_id: &str) -> Result<String> {
    let reply = server
        .as_owner(CREATE_RESET, json!({ "user": user_id }))
        .await?;
    Ok(reply.body["data"]["createPasswordResetLink"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("no reset link: {}", reply.body))
        .to_string())
}

async fn sign_in(server: &Server, peer: [u8; 4], username: &str, password: &str) -> Result<Reply> {
    server
        .send(
            peer,
            &[("x-volt-client", &server.owner_client)],
            SIGN_IN,
            sign_in_variables(username, password),
        )
        .await
}

fn sign_in_variables(username: &str, password: &str) -> Value {
    json!({ "input": {
        "username": username,
        "password": password,
        "device": device("shared-test-device"),
    }})
}

fn access_token(reply: &Reply) -> String {
    reply.body["data"]["signInBrowser"]["accessToken"]
        .as_str()
        .unwrap_or_else(|| panic!("not signed in: {}", reply.body))
        .to_string()
}

#[tokio::test]
async fn an_invite_to_everything_includes_libraries_added_later() -> Result<()> {
    let server = Server::new()?;
    let token = server.invite(json!({ "allLibraries": true })).await?;
    let joined = server.accept(&token, "sam", "sam-phone").await?;
    let session = &joined.body["data"]["acceptInviteBrowser"];
    let path = server._root.path().join("Later");
    std::fs::create_dir_all(&path)?;
    server.app.add_library_root(
        &server.app.system_actor(),
        AddLibraryRoot {
            name: "Later".to_string(),
            path: path.display().to_string(),
            collection_type: None,
        },
    )?;

    let bearer = format!("Bearer {}", session["accessToken"].as_str().unwrap());
    let libraries = server
        .send(
            HOME,
            &[
                (AUTHORIZATION.as_str(), &bearer),
                (COOKIE.as_str(), &joined.cookie_header()),
            ],
            "{libraryRoots{name}}",
            json!({}),
        )
        .await?;
    assert_eq!(
        libraries.body["data"]["libraryRoots"]
            .as_array()
            .map(Vec::len),
        Some(3),
        "{}",
        libraries.body
    );
    Ok(())
}

#[tokio::test]
async fn people_manage_their_own_account_but_nobody_elses() -> Result<()> {
    const RENAME: &str = "mutation Name($id:String!){setUserDisplayName(userId:$id,displayName:\"New name\"){id displayName}}";
    const REVOKE: &str = "mutation Revoke($id:String!){revokeUserSessions(userId:$id)}";
    let server = Server::new()?;
    let other = server.create_user("alex", AssignableRole::User)?;
    let token = server.invite(json!({ "allLibraries": true })).await?;
    let joined = server.accept(&token, "sam", "sam-phone").await?;
    let session = &joined.body["data"]["acceptInviteBrowser"];
    let me = session["viewer"]["id"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {}", session["accessToken"].as_str().unwrap());
    let cookies = joined.cookie_header();
    let headers = [
        (AUTHORIZATION.as_str(), bearer.as_str()),
        (COOKIE.as_str(), cookies.as_str()),
    ];

    for mutation in [RENAME, REVOKE] {
        let refused = server
            .send(HOME, &headers, mutation, json!({ "id": other }))
            .await?;
        assert_eq!(
            refused.body["errors"][0]["message"], "forbidden",
            "{}",
            refused.body
        );
    }
    let renamed = server
        .send(HOME, &headers, RENAME, json!({ "id": me }))
        .await?;
    assert_eq!(
        renamed.body["data"]["setUserDisplayName"]["displayName"], "New name",
        "{}",
        renamed.body
    );
    // They can also see which devices they are signed in on.
    let sessions = server
        .send(HOME, &headers, "{sessions{userId device{name}}}", json!({}))
        .await?;
    assert_eq!(
        sessions.body["data"]["sessions"],
        json!([{ "userId": me, "device": { "name": "Volt on Chrome" } }]),
        "{}",
        sessions.body
    );
    let revoked = server
        .send(HOME, &headers, REVOKE, json!({ "id": me }))
        .await?;
    assert_eq!(
        revoked.body["data"]["revokeUserSessions"], 1,
        "{}",
        revoked.body
    );
    let ended = server
        .send(HOME, &headers, RENAME, json!({ "id": me }))
        .await?;
    assert!(ended.body["errors"].is_array(), "{}", ended.body);
    Ok(())
}

#[tokio::test]
async fn only_the_server_computer_is_offered_owner_setup() -> Result<()> {
    let root = tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = root.path().join("volt.sqlite3");
    config.search_data_dir = root.path().join("search-data");
    let app = Arc::new(App::new(config)?);
    let client = support::approved_client_token(&app)?;
    let router = build_router(app);
    let handshake = router
        .clone()
        .layer(MockConnectInfo(SocketAddr::from((HOME, 4800))))
        .oneshot(Request::get("/api/volt/handshake").body(Body::empty())?)
        .await?;
    let handshake: Value =
        serde_json::from_slice(&to_bytes(handshake.into_body(), usize::MAX).await?)?;
    assert_eq!(handshake["clientAuthorization"], "required");
    assert_eq!(handshake["ownerSetupRequired"], true);
    assert!(handshake["serverName"].is_null());
    for (peer, allowed) in [([127, 0, 0, 1], true), (HOME, false), (INTERNET, false)] {
        let response = router
            .clone()
            .layer(MockConnectInfo(SocketAddr::from((peer, 4800))))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/graphql")
                    .header(CONTENT_TYPE, "application/json")
                    .header("x-volt-client", &client)
                    .body(Body::from(
                        json!({ "query": "{ownerBootstrapStatus{allowed}}" }).to_string(),
                    ))?,
            )
            .await?;
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
        assert_eq!(
            body["data"]["ownerBootstrapStatus"]["allowed"], allowed,
            "{peer:?}: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_saved_account_locked_with_a_pin_can_be_signed_out_without_touching_the_one_in_use()
-> Result<()> {
    const SIGN_OUT: &str = "mutation Out($user:String!){signOutSavedAccount(userId:$user)}";
    let server = Server::new()?;
    let sam = server.create_user("sam", AssignableRole::User)?;
    let alex = server.create_user("alex", AssignableRole::User)?;
    let sam_in = sign_in(&server, HOME, "sam", "first-password").await?;
    let alex_in = sign_in(&server, HOME, "alex", "first-password").await?;
    server.app.set_account_profile_with_action(
        &ActionContext::system(),
        &server.app.system_actor(),
        sam.parse()?,
        AgeGroup::Adult,
        PinChange::Set("2468".into()),
    )?;
    let cookies = format!("{}; {}", sam_in.cookie_header(), alex_in.cookie_header());
    let bearer = format!("Bearer {}", access_token(&alex_in));
    let send = async |cookies: &str, user: &str| {
        server
            .send(
                HOME,
                &[
                    ("x-volt-client", &server.owner_client),
                    (AUTHORIZATION.as_str(), &bearer),
                    (COOKIE.as_str(), cookies),
                ],
                SIGN_OUT,
                json!({ "user": user }),
            )
            .await
    };

    // Another account's cookie filed under Sam's name ends nothing.
    let forged = alex_in.cookie_header().replace(&alex, &sam);
    let refused = send(&forged, &sam).await?;
    assert_eq!(refused.body["data"]["signOutSavedAccount"], false);
    assert_eq!(live_sessions(&server, &alex)?, 1);

    let ended = send(&cookies, &sam).await?;
    assert_eq!(
        ended.body["data"]["signOutSavedAccount"], true,
        "{}",
        ended.body
    );
    assert!(ended.cookies.iter().any(|cookie| {
        cookie.starts_with(&format!("volt_refresh_token.{sam}=;")) && cookie.contains("Max-Age=0")
    }));
    assert!(!ended.cookies.iter().any(|cookie| cookie.contains(&alex)));
    assert_eq!(live_sessions(&server, &sam)?, 0);
    assert_eq!(live_sessions(&server, &alex)?, 1);

    let again = send(&cookies, &sam).await?;
    assert_eq!(again.body["data"]["signOutSavedAccount"], false);
    Ok(())
}

fn live_sessions(server: &Server, user: &str) -> Result<usize> {
    let user_id = user.parse()?;
    Ok(server
        .app
        .sessions(&server.app.system_actor())?
        .into_iter()
        .filter(|session| session.user_id == user_id && !session.revoked)
        .count())
}

#[tokio::test]
async fn setting_your_own_pin_keeps_the_device_you_set_it_on_unlocked() -> Result<()> {
    const SET_PIN: &str =
        "mutation Pin($input:SetAccountProfileInput!){setAccountProfile(input:$input){pinEnabled}}";
    const VIEWER: &str = "{viewer{username}}";
    const REFRESH: &str = "mutation{refreshBrowserSession{viewer{username}}}";
    let server = Server::new()?;
    let elsewhere = sign_in(&server, HOME, "owner", "secret-password").await?;
    let owner = server.as_owner("{viewer{id}}", json!({})).await?;
    let saved = server
        .as_owner(
            SET_PIN,
            json!({ "input": {
                "userId": owner.body["data"]["viewer"]["id"],
                "ageGroup": "ADULT",
                "newPin": "1357",
            }}),
        )
        .await?;
    assert_eq!(
        saved.body["data"]["setAccountProfile"]["pinEnabled"], true,
        "{}",
        saved.body
    );
    let here = server.as_owner(VIEWER, json!({})).await?;
    assert_eq!(
        here.body["data"]["viewer"]["username"], "owner",
        "{}",
        here.body
    );

    let locked = server
        .send(
            HOME,
            &[
                ("x-volt-client", &server.owner_client),
                (COOKIE.as_str(), &elsewhere.cookie_header()),
            ],
            REFRESH,
            json!({}),
        )
        .await?;
    assert_eq!(locked.code(), "PIN_REQUIRED", "{}", locked.body);
    Ok(())
}
