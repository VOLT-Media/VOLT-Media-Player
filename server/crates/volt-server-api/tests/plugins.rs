//! Plugins from the outside: the owner installs a zip, people use its pages, and nobody else
//! gets near the server.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::{App, AppConfig};
use volt_test_support::plugin::Script;

const COMPUTER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
const TELEVISION: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 7.0)";
const PAGES: &str = r#"{ pluginPages(language: "de") }"#;
const OPEN: &str = r#"query($page: String!, $query: JSON) { pluginPage(plugin: "demo", page: $page, language: "en", query: $query) }"#;
const ACT: &str = r#"mutation($page: String!) { runPluginAction(plugin: "demo", page: $page, action: "go", language: "en", values: { a: 1 }) }"#;
const SWITCH: &str = r#"mutation($on: Boolean!) { setPluginEnabled(id: "demo", enabled: $on) }"#;
const REMOVE: &str = r#"mutation { removePlugin(id: "demo") }"#;

struct Server {
    router: Router,
    client: String,
    owner: String,
    member: String,
    _files: tempfile::TempDir,
}

impl Server {
    fn start() -> Result<Self> {
        let files = tempfile::tempdir()?;
        let app = Arc::new(App::new(AppConfig {
            database_path: files.path().join("volt.sqlite3"),
            search_data_dir: files.path().join("search"),
            playback_hls_root_dir: files.path().join("hls"),
            smg_base_url: None,
            ..AppConfig::default()
        })?);
        let owner = support::owner_access_token(&app, "owner-browser")?;
        let member = member(&app)?;
        let client = support::approved_client_token(&app)?;
        let router =
            build_router(app).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 8096))));
        Ok(Self {
            router,
            client,
            owner,
            member,
            _files: files,
        })
    }

    async fn send(
        &self,
        token: &str,
        device: &str,
        request: Request<Body>,
    ) -> Result<(StatusCode, Value)> {
        let (mut parts, body) = request.into_parts();
        for (name, value) in [
            ("x-volt-client", self.client.as_str()),
            ("authorization", &format!("Bearer {token}")),
            ("user-agent", device),
        ] {
            parts.headers.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes())?,
                value.parse()?,
            );
        }
        let response = self
            .router
            .clone()
            .oneshot(Request::from_parts(parts, body))
            .await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    async fn upload(&self, token: &str, step: &str, zip: Vec<u8>) -> Result<(StatusCode, Value)> {
        let request = Request::post(format!("/api/volt/plugins/{step}")).body(Body::from(zip))?;
        self.send(token, COMPUTER, request).await
    }

    async fn ask_from(
        &self,
        device: &str,
        token: &str,
        query: &str,
        variables: Value,
    ) -> Result<Value> {
        let request = Request::post("/graphql")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "query": query, "variables": variables }).to_string(),
            ))?;
        Ok(self.send(token, device, request).await?.1)
    }

    /// The only field of a query that has to succeed.
    async fn ask(&self, token: &str, query: &str, variables: Value) -> Result<Value> {
        field(&self.ask_from(COMPUTER, token, query, variables).await?)
    }

    /// The message of a query that has to fail.
    async fn refused(&self, token: &str, query: &str, variables: Value) -> Result<String> {
        refusal(&self.ask_from(COMPUTER, token, query, variables).await?)
    }
}

fn field(answer: &Value) -> Result<Value> {
    ensure!(answer["errors"].is_null(), "{answer:#}");
    Ok(answer["data"]
        .as_object()
        .and_then(|data| data.values().next())
        .context("no field")?
        .clone())
}

fn refusal(answer: &Value) -> Result<String> {
    Ok(answer["errors"][0]["message"]
        .as_str()
        .with_context(|| format!("{answer:#}"))?
        .to_string())
}

/// Somebody who may manage the server, but does not own it.
fn member(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "robin".into(),
        display_name: "Robin".into(),
        password: "robin-password".into(),
        role: AssignableRole::Admin,
    })?;
    let session = app.sign_in(SignInCommand {
        username: "robin".into(),
        password: "robin-password".into(),
        device: DeviceRegistration {
            client_device_id: "robin-phone".into(),
            name: "Phone".into(),
            platform: "ios".into(),
        },
        request_is_remote: false,
    })?;
    Ok(session.access_token)
}

fn demo() -> Script {
    Script::new("demo").answers(json!({ "ok": { "title": "Hello", "notice": "Done" } }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_zip_becomes_a_plugin_people_can_use() -> Result<()> {
    let server = Server::start()?;
    let (owner, member) = (server.owner.as_str(), server.member.as_str());
    assert_eq!(
        server.ask(owner, "{ installedPlugins }", json!({})).await?,
        json!([])
    );

    let (status, offered) = server.upload(owner, "inspect", demo().zip()).await?;
    assert_eq!(status, StatusCode::OK, "{offered}");
    assert_eq!(offered["manifest"]["version"], "1.0.0");
    assert!(offered["installedVersion"].is_null());
    assert_eq!(
        server.ask(owner, "{ installedPlugins }", json!({})).await?,
        json!([]),
        "looking installs nothing"
    );

    let (status, installed) = server.upload(owner, "install", demo().zip()).await?;
    assert_eq!((status, &installed["id"]), (StatusCode::OK, &json!("demo")));
    let pages = server.ask(member, PAGES, json!({})).await?;
    assert_eq!(pages.as_array().context("pages")?.len(), 1, "{pages}");
    assert_eq!(pages[0]["title"], "Vorführseite");
    assert_eq!(
        server
            .ask(
                member,
                OPEN,
                json!({ "page": "main", "query": { "q": "x" } })
            )
            .await?["title"],
        "Hello"
    );
    let done = server.ask(member, ACT, json!({ "page": "main" })).await?;
    assert_eq!(
        (&done["notice"], &done["view"]["title"]),
        (&json!("Done"), &json!("Hello"))
    );

    let log = server.ask(owner, "{ auditLog(page: { limit: 1 }) { nodes { action summaryJson } } }", json!({})).await?;
    assert_eq!((&log["nodes"][0]["action"], &log["nodes"][0]["summaryJson"]["name"]), (&json!("plugin_installed"), &json!("Demo")));
    let newer = demo().with("version", json!("1.1.0"));
    let (_, offered) = server.upload(owner, "inspect", newer.zip()).await?;
    assert_eq!(offered["installedVersion"], "1.0.0");
    server.upload(owner, "install", newer.zip()).await?;
    let list = server.ask(owner, "{ installedPlugins }", json!({})).await?;
    assert_eq!(
        (
            list.as_array().context("list")?.len(),
            &list[0]["manifest"]["version"]
        ),
        (1, &json!("1.1.0"))
    );

    server.ask(owner, SWITCH, json!({ "on": false })).await?;
    assert_eq!(server.ask(member, PAGES, json!({})).await?, json!([]));
    server
        .refused(member, OPEN, json!({ "page": "main" }))
        .await?;
    server.ask(owner, SWITCH, json!({ "on": true })).await?;
    assert_eq!(
        server.ask(member, OPEN, json!({ "page": "main" })).await?["title"],
        "Hello"
    );

    server.ask(owner, REMOVE, json!({})).await?;
    assert_eq!(
        server.ask(owner, "{ installedPlugins }", json!({})).await?,
        json!([])
    );
    server
        .refused(member, OPEN, json!({ "page": "main" }))
        .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_manages_plugins_and_never_from_a_tv() -> Result<()> {
    let server = Server::start()?;
    let (owner, member) = (server.owner.as_str(), server.member.as_str());
    for step in ["inspect", "install"] {
        assert_eq!(
            server.upload(member, step, demo().zip()).await?.0,
            StatusCode::FORBIDDEN,
            "{step}"
        );
        assert_eq!(
            server.upload("nobody", step, demo().zip()).await?.0,
            StatusCode::UNAUTHORIZED,
            "{step}"
        );
    }
    server.upload(owner, "install", demo().zip()).await?;
    server
        .refused(member, "{ installedPlugins }", json!({}))
        .await?;
    server
        .refused(member, SWITCH, json!({ "on": false }))
        .await?;
    server.refused(member, REMOVE, json!({})).await?;
    for query in [OPEN, ACT] {
        assert!(
            server
                .refused(member, query, json!({ "page": "manage" }))
                .await?
                .contains("owner")
        );
        server
            .ask(owner, query, json!({ "page": "manage" }))
            .await?;
        let on_tv = server
            .ask_from(TELEVISION, owner, query, json!({ "page": "manage" }))
            .await?;
        assert!(refusal(&on_tv)?.contains("TV"), "{on_tv}");
        field(
            &server
                .ask_from(TELEVISION, owner, query, json!({ "page": "main" }))
                .await?,
        )?;
    }
    assert_eq!(
        server
            .ask(owner, PAGES, json!({}))
            .await?
            .as_array()
            .context("pages")?
            .len(),
        2
    );
    let on_tv = field(&server.ask_from(TELEVISION, owner, PAGES, json!({})).await?)?;
    assert_eq!(on_tv.as_array().context("pages")?.len(), 1, "{on_tv}");
    for query in ["{ installedPlugins }", REMOVE] {
        refusal(&server.ask_from(TELEVISION, owner, query, json!({})).await?)?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn anything_that_is_not_a_plugin_is_refused_with_a_reason() -> Result<()> {
    let server = Server::start()?;
    let unknown = demo().with("permissions", json!(["everything"]));
    for zip in [
        b"not a zip".to_vec(),
        unknown.zip(),
        demo().with("plugin", json!(99)).zip(),
    ] {
        for step in ["inspect", "install"] {
            let (status, answer) = server.upload(&server.owner, step, zip.clone()).await?;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                answer["message"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty()),
                "{answer}"
            );
        }
    }
    let (status, _) = server
        .upload(&server.owner, "install", vec![0; 10 * 1024 * 1024])
        .await?;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        server
            .ask(&server.owner, "{ installedPlugins }", json!({}))
            .await?,
        json!([])
    );
    Ok(())
}
