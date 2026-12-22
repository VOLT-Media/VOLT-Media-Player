mod support;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::App;
use volt_server_core::audit::model::{AuditLogFilter, AuditLogPage};

use support::{approved_client_token, run_datastore_case};

const LOOPBACK: [u8; 4] = [127, 0, 0, 1];
const LAN: [u8; 4] = [192, 168, 1, 20];

fn router_from(app: &Arc<App>, peer: [u8; 4]) -> axum::Router {
    build_router(app.clone()).layer(MockConnectInfo(SocketAddr::from((peer, 4700))))
}

struct HttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body).context("response body is not JSON")
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_string))
            .collect()
    }

    fn cookie_pair(&self, name: &str) -> Option<String> {
        self.set_cookies()
            .into_iter()
            .map(|cookie| cookie.split(';').next().unwrap_or_default().trim().to_string())
            .find(|pair| pair.split_once('=').is_some_and(|(key, _)| key == name))
    }
}

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> Result<HttpResponse> {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let request = match body {
        Some(body) => builder
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))?,
        None => builder.body(Body::empty())?,
    };
    let response = router.clone().oneshot(request).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

async fn graphql(
    router: &axum::Router,
    query: &str,
    variables: Value,
    headers: &[(&str, String)],
) -> Result<HttpResponse> {
    send(
        router,
        "POST",
        "/graphql",
        headers,
        Some(json!({ "query": query, "variables": variables })),
    )
    .await
}

fn client_header(token: &str) -> (&'static str, String) {
    ("x-volt-client", token.to_string())
}

fn bearer(token: &str) -> (&'static str, String) {
    (AUTHORIZATION.as_str(), format!("Bearer {token}"))
}

fn error_code(json: &Value) -> Option<&str> {
    json["errors"][0]["extensions"]["code"].as_str()
}

const REQUEST_AUTHORIZATION: &str = r#"
    mutation Request($input: ClientAuthorizationInput!) {
      requestClientAuthorization(input: $input) {
        state
        pairingCode
        clientToken
        pollAfterSeconds
      }
    }
"#;

const AUTHORIZATION_STATUS: &str = r#"
    query Status($clientDeviceId: String!) {
      clientAuthorizationStatus(clientDeviceId: $clientDeviceId) {
        state
        pairingCode
        clientToken
        pollAfterSeconds
      }
    }
"#;

const SIGN_IN: &str = r#"
    mutation SignIn($input: SignInInput!) {
      signIn(input: $input) {
        viewer { id username role }
        accessToken
      }
    }
"#;

fn request_input(client_device_id: &str) -> Value {
    json!({
        "input": {
            "clientDeviceId": client_device_id,
            "name": "Living room TV",
            "platform": "flutter_android"
        }
    })
}

async fn request_authorization(
    router: &axum::Router,
    client_device_id: &str,
    headers: &[(&str, String)],
) -> Result<(HttpResponse, Value)> {
    let response = graphql(
        router,
        REQUEST_AUTHORIZATION,
        request_input(client_device_id),
        headers,
    )
    .await?;
    let json = response.json()?;
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    let payload = json["data"]["requestClientAuthorization"].clone();
    Ok((response, payload))
}

async fn authorization_status(
    router: &axum::Router,
    client_device_id: &str,
) -> Result<(HttpResponse, Value)> {
    let response = graphql(
        router,
        AUTHORIZATION_STATUS,
        json!({ "clientDeviceId": client_device_id }),
        &[],
    )
    .await?;
    let json = response.json()?;
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    let payload = json["data"]["clientAuthorizationStatus"].clone();
    Ok((response, payload))
}

/// Owner signed in from an approved loopback admin client.
struct Admin {
    client_token: String,
    access_token: String,
}

impl Admin {
    fn headers(&self) -> Vec<(&'static str, String)> {
        vec![client_header(&self.client_token), bearer(&self.access_token)]
    }
}

async fn owner_admin(app: &Arc<App>) -> Result<Admin> {
    let client_token = approved_client_token(app)?;
    let access_token = support::owner_access_token(app, "owner-admin-console")?;
    Ok(Admin {
        client_token,
        access_token,
    })
}

fn audit_actions(app: &App) -> Result<Vec<String>> {
    let (entries, _) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage {
            limit: 500,
            offset: 0,
        },
    )?;
    Ok(entries.into_iter().map(|entry| entry.action).collect())
}

fn assert_pairing_code(code: &str) {
    assert_eq!(code.len(), 7, "pairing code {code}");
    assert_eq!(&code[3..4], "-", "pairing code {code}");
    assert!(
        code.chars()
            .filter(|character| *character != '-')
            .all(|character| "23456789ABCDEFGHJKMNPQRSTUVWXYZ".contains(character)),
        "pairing code {code} uses an ambiguous character"
    );
}

#[tokio::test]
async fn knowing_a_device_id_cannot_claim_or_reset_its_approval() -> Result<()> {
    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        let admin = owner_admin(&app).await?;
        let lan = router_from(&app, LAN);
        let local = router_from(&app, LOOPBACK);
        let (_, pending) = request_authorization(&lan, "private-pairing", &[]).await?;
        let approved = graphql(&local,
            "mutation Approve($code: String) { approveClient(pairingCode: $code) { state } }",
            json!({ "code": pending["pairingCode"] }), &admin.headers()).await?.json()?;
        assert!(approved["errors"].is_null(), "{approved}");

        let stolen = graphql(&lan, AUTHORIZATION_STATUS,
            json!({ "clientDeviceId": "private-pairing" }), &[]).await?.json()?;
        assert!(stolen["data"]["clientAuthorizationStatus"]["clientToken"].is_null(),
            "a public device ID must not grant the waiting client's credential");
        let reset = graphql(&lan, REQUEST_AUTHORIZATION,
            request_input("private-pairing"), &[]).await?.json()?;
        assert!(reset["errors"].is_array(), "an unproved request must not reset approval");
        let state = app.authorized_clients(&app.system_actor(), None)?;
        assert!(state.iter().any(|client| client.client_device_id == "private-pairing"
            && client.state == volt_server_core::clients::model::ClientAuthorizationState::Approved));
        Ok(())
    }).await
}

#[tokio::test]
async fn unauthorised_client_is_blocked_and_handshake_reveals_nothing() -> Result<()> {
    run_datastore_case(|config, _, engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), engine);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let router = router_from(&app, LAN);

        let handshake = send(&router, "GET", "/api/volt/handshake", &[], None).await?;
        assert_eq!(handshake.status, StatusCode::OK);
        let handshake = handshake.json()?;
        assert_eq!(handshake["product"], "volt");
        assert_eq!(handshake["protocol"], 1);
        assert_eq!(handshake["clientAuthorization"], "required");
        assert!(handshake["ownerSetupRequired"].is_null());
        for hidden in ["serverName", "serverId", "version"] {
            assert!(handshake.get(hidden).is_none(), "{hidden} leaked: {handshake}");
        }

        let health = send(&router, "GET", "/health", &[], None).await?;
        assert_eq!(health.status, StatusCode::OK);
        assert_eq!(health.text(), "status=ok");

        let viewer = graphql(&router, "query { viewer { id } }", json!({}), &[]).await?;
        assert_eq!(viewer.status, StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(&viewer.json()?), Some("CLIENT_NOT_AUTHORIZED"));

        let sign_in = graphql(
            &router,
            SIGN_IN,
            json!({
                "input": {
                    "username": "owner",
                    "password": "secret-password",
                    "device": { "clientDeviceId": "lan-tv", "name": "TV", "platform": "tv" }
                }
            }),
            &[],
        )
        .await?;
        assert_eq!(sign_in.status, StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(&sign_in.json()?), Some("CLIENT_NOT_AUTHORIZED"));

        // Mixing a public field with a private one is still refused.
        let mixed = graphql(
            &router,
            r#"query { clientAuthorizationStatus(clientDeviceId: "x") { state } serverIdentity { name } }"#,
            json!({}),
            &[],
        )
        .await?;
        assert_eq!(mixed.status, StatusCode::UNAUTHORIZED);

        let forged = graphql(
            &router,
            "query { viewer { id } }",
            json!({}),
            &[client_header("vc_not-a-real-token")],
        )
        .await?;
        assert_eq!(forged.status, StatusCode::UNAUTHORIZED);

        let artwork = send(&router, "GET", "/artwork/cache/abc/poster", &[], None).await?;
        assert_eq!(artwork.status, StatusCode::UNAUTHORIZED);
        let lease = send(&router, "GET", "/media/leases/unknown/master.m3u8", &[], None).await?;
        assert_eq!(lease.status, StatusCode::UNAUTHORIZED);
        Ok(())
    })
    .await
}

#[tokio::test]
async fn pending_client_is_approved_by_pairing_code_and_receives_its_token_once() -> Result<()> {
    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        let admin = owner_admin(&app).await?;
        let lan = router_from(&app, LAN);
        let local = router_from(&app, LOOPBACK);

        let (initial_request, pending) = request_authorization(&lan, "tv-1", &[]).await?;
        assert_eq!(pending["state"], "PENDING");
        let token = pending["clientToken"].as_str().context("private pairing token")?.to_string();
        let blocked = graphql(&lan, "query { serverIdentity { id } }", json!({}), &[client_header(&token)]).await?;
        assert_eq!(blocked.status, StatusCode::UNAUTHORIZED, "pending credentials grant no data access");
        assert_eq!(pending["pollAfterSeconds"], 3);
        let code = pending["pairingCode"].as_str().context("pairing code")?.to_string();
        assert_pairing_code(&code);

        let (_, again) = request_authorization(&lan, "tv-1", &[client_header(&token)]).await?;
        assert_eq!(again["pairingCode"], code.as_str(), "requests are idempotent");

        let handshake = send(&lan, "GET", "/api/volt/handshake?clientDeviceId=tv-1", &[], None)
            .await?
            .json()?;
        assert_eq!(handshake["clientAuthorization"], "pending");
        assert!(handshake.get("serverName").is_none());

        let (_, status) = authorization_status(&lan, "tv-1").await?;
        assert_eq!(status["state"], "PENDING");
        assert_eq!(status["pairingCode"], code.as_str());

        let listed = graphql(
            &local,
            r#"query { clients(state: PENDING) { id clientDeviceId name platform pairingCode remoteAddress requestedAt } }"#,
            json!({}),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert!(listed["errors"].is_null(), "{listed}");
        let pending_clients = listed["data"]["clients"].as_array().context("clients")?;
        assert_eq!(pending_clients.len(), 1);
        assert_eq!(pending_clients[0]["clientDeviceId"], "tv-1");
        assert_eq!(pending_clients[0]["remoteAddress"], "192.168.1.20");
        assert!(pending_clients[0]["requestedAt"].as_str().is_some_and(|at| at.ends_with('Z')));

        let approved = graphql(
            &local,
            r#"mutation Approve($code: String) {
                 approveClient(pairingCode: $code) { state pairingCode decidedAt decidedBy { username } }
               }"#,
            json!({ "code": code.replace('-', "").to_lowercase() }),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert!(approved["errors"].is_null(), "{approved}");
        assert_eq!(approved["data"]["approveClient"]["state"], "APPROVED");
        assert!(approved["data"]["approveClient"]["pairingCode"].is_null());
        assert_eq!(approved["data"]["approveClient"]["decidedBy"]["username"], "owner");

        let (_, status) = authorization_status(&lan, "tv-1").await?;
        assert_eq!(status["state"], "APPROVED");
        assert!(status["clientToken"].is_null(), "polling never reveals a token");
        let cookie = initial_request
            .cookie_pair("volt_client")
            .context("volt_client cookie")?;
        assert_eq!(cookie, format!("volt_client={token}"));
        assert!(
            initial_request
                .set_cookies()
                .iter()
                .any(|cookie| cookie.contains("HttpOnly"))
        );

        let (_, second_poll) = authorization_status(&lan, "tv-1").await?;
        assert_eq!(second_poll["state"], "APPROVED");
        assert!(second_poll["clientToken"].is_null(), "token is handed out once");

        let viewer = graphql(&lan, "query { viewer { id } }", json!({}), &[client_header(&token)])
            .await?;
        assert_eq!(viewer.status, StatusCode::OK);
        assert!(viewer.json()?["data"]["viewer"].is_null());

        let by_cookie = graphql(
            &lan,
            "query { serverIdentity { id name version ownerSetupRequired accountCreationAllowed } }",
            json!({}),
            &[(COOKIE.as_str(), cookie.clone())],
        )
        .await?
        .json()?;
        assert!(by_cookie["errors"].is_null(), "{by_cookie}");
        assert_eq!(by_cookie["data"]["serverIdentity"]["name"], "Volt");
        assert_eq!(by_cookie["data"]["serverIdentity"]["ownerSetupRequired"], false);
        assert_eq!(by_cookie["data"]["serverIdentity"]["accountCreationAllowed"], false);

        let handshake = send(&lan, "GET", "/api/volt/handshake", &[client_header(&token)], None)
            .await?
            .json()?;
        assert_eq!(handshake["clientAuthorization"], "approved");
        assert_eq!(handshake["ownerSetupRequired"], false);
        assert_eq!(handshake["serverName"], "Volt");
        assert!(handshake["serverId"].as_str().is_some_and(|id| !id.is_empty()));
        assert!(handshake["version"].as_str().is_some());

        let health = send(&lan, "GET", "/health", &[client_header(&token)], None).await?;
        assert!(health.text().contains("datastore="));

        // Re-requesting while holding the token keeps the client approved.
        let (_, still_approved) =
            request_authorization(&lan, "tv-1", &[client_header(&token)]).await?;
        assert_eq!(still_approved["state"], "APPROVED");
        assert!(still_approved["clientToken"].is_null());

        let actions = audit_actions(&app)?;
        assert!(actions.iter().any(|action| action == "request_client_authorization"));
        assert!(actions.iter().any(|action| action == "approve_client"));
        Ok(())
    })
    .await
}

#[tokio::test]
async fn denied_and_revoked_clients_lose_access_and_their_sessions() -> Result<()> {
    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        let admin = owner_admin(&app).await?;
        let lan = router_from(&app, LAN);
        let local = router_from(&app, LOOPBACK);

        // Deny a pending request.
        let (_, stranger) = request_authorization(&lan, "stranger", &[]).await?;
        let stranger_token = stranger["clientToken"].as_str().context("stranger token")?;
        let stranger_id = app
            .client_for_device_id("stranger")?
            .context("stranger client")?
            .id
            .to_string();
        let denied = graphql(
            &local,
            r#"mutation Deny($id: ID!) { denyClient(id: $id) { state pairingCode } }"#,
            json!({ "id": stranger_id }),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert!(denied["errors"].is_null(), "{denied}");
        assert_eq!(denied["data"]["denyClient"]["state"], "DENIED");
        let (_, status) = authorization_status(&lan, "stranger").await?;
        assert_eq!(status["state"], "DENIED");
        assert!(status["pairingCode"].is_null());
        let handshake = send(&lan, "GET", "/api/volt/handshake?clientDeviceId=stranger", &[], None)
            .await?
            .json()?;
        assert_eq!(handshake["clientAuthorization"], "denied");

        // A denied client may ask again and gets a fresh code.
        let (_, retry) = request_authorization(&lan, "stranger", &[client_header(stranger_token)]).await?;
        assert_eq!(retry["state"], "PENDING");
        assert_pairing_code(retry["pairingCode"].as_str().context("new code")?);

        // Approve a second client, sign in from it, then revoke it.
        let (_, pending) = request_authorization(&lan, "phone", &[]).await?;
        let code = pending["pairingCode"].as_str().context("code")?.to_string();
        let approved = graphql(
            &local,
            r#"mutation Approve($code: String) { approveClient(pairingCode: $code) { id state } }"#,
            json!({ "code": code }),
            &admin.headers(),
        )
        .await?
        .json()?;
        let phone_id = approved["data"]["approveClient"]["id"]
            .as_str()
            .context("phone id")?
            .to_string();
        let (_, status) = authorization_status(&lan, "phone").await?;
        assert_eq!(status["state"], "APPROVED");
        let phone_token = pending["clientToken"].as_str().context("phone token")?.to_string();

        let signed_in = graphql(
            &lan,
            SIGN_IN,
            json!({
                "input": {
                    "username": "owner",
                    "password": "secret-password",
                    "device": { "clientDeviceId": "spoofed-other-install", "name": "Phone", "platform": "ios" }
                }
            }),
            &[client_header(&phone_token)],
        )
        .await?
        .json()?;
        assert!(signed_in["errors"].is_null(), "{signed_in}");
        let phone_access = signed_in["data"]["signIn"]["accessToken"]
            .as_str()
            .context("phone access token")?
            .to_string();

        let revoked = graphql(
            &local,
            r#"mutation Revoke($id: ID!) { revokeClient(id: $id) { state } }"#,
            json!({ "id": phone_id }),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert!(revoked["errors"].is_null(), "{revoked}");
        assert_eq!(revoked["data"]["revokeClient"]["state"], "REVOKED");

        let blocked = graphql(
            &lan,
            "query { viewer { id } }",
            json!({}),
            &[client_header(&phone_token)],
        )
        .await?;
        assert_eq!(blocked.status, StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(&blocked.json()?), Some("CLIENT_NOT_AUTHORIZED"));

        let handshake = send(&lan, "GET", "/api/volt/handshake", &[client_header(&phone_token)], None)
            .await?
            .json()?;
        assert_eq!(handshake["clientAuthorization"], "denied");

        // The phone's session ended with the revocation, even from an approved client.
        let session_after_revoke = graphql(
            &local,
            "query { viewer { id } }",
            json!({}),
            &[client_header(&admin.client_token), bearer(&phone_access)],
        )
        .await?;
        assert_eq!(session_after_revoke.status, StatusCode::UNAUTHORIZED);

        // Revoking a pending client is a state conflict.
        let conflict = graphql(
            &local,
            r#"mutation Revoke($id: ID!) { revokeClient(id: $id) { state } }"#,
            json!({ "id": stranger_id }),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert_eq!(error_code(&conflict), Some("CLIENT_STATE_CONFLICT"));

        let actions = audit_actions(&app)?;
        assert!(actions.iter().any(|action| action == "deny_client"));
        assert!(actions.iter().any(|action| action == "revoke_client"));
        Ok(())
    })
    .await
}

#[tokio::test]
async fn first_run_loopback_request_is_auto_approved() -> Result<()> {
    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        let local = router_from(&app, LOOPBACK);
        let lan = router_from(&app, LAN);

        // Remote and proxied requests are never auto-approved.
        let (_, remote) = request_authorization(&lan, "lan-browser", &[]).await?;
        assert_eq!(remote["state"], "PENDING");
        let (_, proxied) = request_authorization(
            &local,
            "proxied-browser",
            &[("x-forwarded-for", "203.0.113.7".to_string())],
        )
        .await?;
        assert_eq!(proxied["state"], "PENDING");

        let (response, approved) = request_authorization(&local, "local-browser", &[]).await?;
        assert_eq!(approved["state"], "APPROVED");
        assert!(approved["pairingCode"].is_null());
        let token = approved["clientToken"].as_str().context("token")?.to_string();
        let cookie = response.cookie_pair("volt_client").context("cookie")?;
        assert_eq!(cookie, format!("volt_client={token}"));

        let handshake = send(
            &local,
            "GET",
            "/api/volt/handshake",
            &[(COOKIE.as_str(), cookie.clone())],
            None,
        )
        .await?
        .json()?;
        assert_eq!(handshake["clientAuthorization"], "approved");
        assert_eq!(handshake["ownerSetupRequired"], true);

        let bootstrap = graphql(
            &local,
            r#"mutation Bootstrap($input: BootstrapOwnerInput!) {
                 bootstrapOwnerBrowser(input: $input) { viewer { id username role } }
               }"#,
            json!({
                "input": {
                    "username": "owner",
                    "displayName": "Owner",
                    "password": "secret-password",
                    "device": {
                        "clientDeviceId": "local-browser",
                        "name": "Browser",
                        "platform": "web"
                    }
                }
            }),
            &[(COOKIE.as_str(), cookie)],
        )
        .await?;
        let bootstrap_json = bootstrap.json()?;
        assert!(bootstrap_json["errors"].is_null(), "{bootstrap_json}");
        assert_eq!(
            bootstrap_json["data"]["bootstrapOwnerBrowser"]["viewer"]["role"],
            "ADMIN"
        );
        let owner_id = bootstrap_json["data"]["bootstrapOwnerBrowser"]["viewer"]["id"]
            .as_str()
            .context("owner id")?;
        assert!(bootstrap.cookie_pair("volt_refresh_token").is_some());
        assert!(
            bootstrap
                .cookie_pair(&format!("volt_refresh_token.{owner_id}"))
                .is_some()
        );

        // Another app on this computer, let in by loopback trust.
        let (_, other_local) = request_authorization(&local, "other-local-app", &[]).await?;
        assert_eq!(other_local["state"], "APPROVED");
        let other_token = other_local["clientToken"]
            .as_str()
            .context("other token")?
            .to_string();

        // With an owner in place, loopback trust is an owner setting.
        let owner_access = support::owner_access_token(&app, "local-browser")?;
        let turned_off = graphql(
            &local,
            r#"mutation { setServerAccessPolicy(input: { trustLoopbackClients: false }) { id } }"#,
            json!({}),
            &[client_header(&token), bearer(&owner_access)],
        )
        .await?
        .json()?;
        assert!(turned_off["errors"].is_null(), "{turned_off}");
        let (_, untrusted) = request_authorization(&local, "second-local", &[]).await?;
        assert_eq!(untrusted["state"], "PENDING");

        // Withdrawing trust revokes what it let in, except the client making the change.
        let (_, other_status) = authorization_status(&local, "other-local-app").await?;
        assert_eq!(other_status["state"], "REVOKED");
        let other_handshake = send(
            &local,
            "GET",
            "/api/volt/handshake",
            &[client_header(&other_token)],
            None,
        )
        .await?
        .json()?;
        assert_ne!(other_handshake["clientAuthorization"], "approved");
        let (_, own_status) = authorization_status(&local, "local-browser").await?;
        assert_eq!(own_status["state"], "APPROVED");

        let actions = audit_actions(&app)?;
        assert!(actions.iter().any(|action| action == "set_server_access_policy"));
        Ok(())
    })
    .await
}

#[tokio::test]
async fn create_account_follows_the_owner_policy() -> Result<()> {
    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        let admin = owner_admin(&app).await?;
        let local = router_from(&app, LOOPBACK);
        let client = [client_header(&admin.client_token)];
        let create = r#"
            mutation Create($input: CreateAccountInput!) {
              createAccount(input: $input) { viewer { id username displayName role } accessToken }
            }
        "#;
        let input = |username: &str, password: &str| {
            json!({
                "input": {
                    "username": username,
                    "displayName": "Guest",
                    "password": password,
                    "device": { "clientDeviceId": "guest-phone", "name": "Phone", "platform": "ios" }
                }
            })
        };

        let disabled = graphql(&local, create, input("guest", "long-password"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&disabled), Some("ACCOUNT_CREATION_DISABLED"));

        let identity = graphql(
            &local,
            r#"mutation { setServerAccessPolicy(input: { accountCreationAllowed: true }) { accountCreationAllowed ownerSetupRequired } }"#,
            json!({}),
            &admin.headers(),
        )
        .await?
        .json()?;
        assert!(identity["errors"].is_null(), "{identity}");
        assert_eq!(
            identity["data"]["setServerAccessPolicy"]["accountCreationAllowed"],
            true
        );

        let created = graphql(&local, create, input("guest", "long-password"), &client)
            .await?
            .json()?;
        assert!(created["errors"].is_null(), "{created}");
        assert_eq!(created["data"]["createAccount"]["viewer"]["username"], "guest");
        assert_eq!(created["data"]["createAccount"]["viewer"]["role"], "USER");
        let guest_access = created["data"]["createAccount"]["accessToken"]
            .as_str()
            .context("guest access")?
            .to_string();

        let taken = graphql(&local, create, input("guest", "long-password"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&taken), Some("USERNAME_TAKEN"));
        let owner_taken = graphql(&local, create, input(" owner ", "long-password"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&owner_taken), Some("USERNAME_TAKEN"));
        let short = graphql(&local, create, input("guest2", "short"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&short), Some("PASSWORD_TOO_SHORT"));
        let common = graphql(&local, create, input("guest2", "Password1"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&common), Some("PASSWORD_TOO_COMMON"));
        let blank = graphql(&local, create, input("   ", "long-password"), &client)
            .await?
            .json()?;
        assert_eq!(error_code(&blank), Some("INVALID_USERNAME"));

        // A regular account cannot change the access policy or manage clients.
        let guest_headers = [client_header(&admin.client_token), bearer(&guest_access)];
        let forbidden = graphql(
            &local,
            r#"mutation { setServerAccessPolicy(input: { accountCreationAllowed: false }) { id } }"#,
            json!({}),
            &guest_headers,
        )
        .await?
        .json()?;
        assert_eq!(error_code(&forbidden), Some("FORBIDDEN"));
        let clients = graphql(&local, "query { clients { id } }", json!({}), &guest_headers)
            .await?
            .json()?;
        assert_eq!(error_code(&clients), Some("FORBIDDEN"));

        // Browser flow: per-account refresh cookie alongside the legacy one.
        let browser = graphql(
            &local,
            r#"mutation Create($input: CreateAccountInput!) {
                 createAccountBrowser(input: $input) { viewer { id } accessToken }
               }"#,
            input("guest-browser", "long-password"),
            &client,
        )
        .await?;
        let browser_json = browser.json()?;
        assert!(browser_json["errors"].is_null(), "{browser_json}");
        let user_id = browser_json["data"]["createAccountBrowser"]["viewer"]["id"]
            .as_str()
            .context("user id")?
            .to_string();
        let account_cookie_name = format!("volt_refresh_token.{user_id}");
        let account_cookie = browser
            .cookie_pair(&account_cookie_name)
            .context("per-account refresh cookie")?;
        assert!(browser.cookie_pair("volt_refresh_token").is_some());

        let refreshed = graphql(
            &local,
            r#"mutation Refresh($userId: String) {
                 refreshBrowserSession(userId: $userId) { viewer { id } }
               }"#,
            json!({ "userId": user_id }),
            &[
                client_header(&admin.client_token),
                (COOKIE.as_str(), account_cookie.clone()),
            ],
        )
        .await?;
        let refreshed_json = refreshed.json()?;
        assert!(refreshed_json["errors"].is_null(), "{refreshed_json}");
        assert_eq!(
            refreshed_json["data"]["refreshBrowserSession"]["viewer"]["id"],
            user_id.as_str()
        );
        let rotated = refreshed
            .cookie_pair(&account_cookie_name)
            .context("rotated per-account cookie")?;
        assert_ne!(rotated, account_cookie);
        // The legacy cookie was not the one used, so it is left alone.
        assert!(refreshed.cookie_pair("volt_refresh_token").is_none());

        let actions = audit_actions(&app)?;
        assert!(actions.iter().any(|action| action == "create_account"));
        Ok(())
    })
    .await
}

#[tokio::test]
async fn cli_style_approval_by_code_and_id() -> Result<()> {
    use volt_server_core::clients::model::{ClientAuthorizationState, ClientSelector};

    run_datastore_case(|config, _, _| async move {
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let lan = router_from(&app, LAN);
        let (_, pending) = request_authorization(&lan, "headless", &[]).await?;
        let code = pending["pairingCode"].as_str().context("code")?.to_string();

        let system = app.system_actor();
        let context = app.cli_action_context();
        let listed = app.authorized_clients(&system, Some(ClientAuthorizationState::Pending))?;
        assert_eq!(listed.len(), 1);
        let approved =
            app.approve_client_with_action(&context, &system, ClientSelector::PairingCode(code))?;
        assert_eq!(approved.state, ClientAuthorizationState::Approved);
        let revoked =
            app.revoke_client_with_action(&context, &system, ClientSelector::Id(approved.id))?;
        assert_eq!(revoked.state, ClientAuthorizationState::Revoked);
        assert!(
            app.authorized_clients(&system, Some(ClientAuthorizationState::Pending))?
                .is_empty()
        );
        Ok(())
    })
    .await
}
