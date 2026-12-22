use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
}

fn owner_access_token(app: &App, device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

async fn request(
    router: axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, String)> {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(body) = body {
        builder = builder.header(CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body)?)
    } else {
        Body::empty()
    };
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(body)?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, String::from_utf8(body.to_vec())?))
}

async fn request_with_headers(
    router: axum::Router,
    method: Method,
    uri: &str,
    authorization: &str,
    body: Option<Value>,
) -> Result<(StatusCode, String)> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(AUTHORIZATION, authorization);
    let body = if let Some(body) = body {
        builder = builder.header(CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body)?)
    } else {
        Body::empty()
    };
    let response = router.oneshot(builder.body(body)?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, String::from_utf8(body.to_vec())?))
}

const TV_AUTHORIZATION: &str = r#"MediaBrowser Client="Volt TV", Device="Living Room TV", DeviceId="tv-device-1", Version="1.2.3""#;

#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_enabled_should_report_true_without_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let (status, body) =
            request(router(app), Method::GET, "/QuickConnect/Enabled", None, None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "true");
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_should_sign_in_a_device_after_a_user_approves_its_code() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "quick-connect-owner-phone")?;
        let router = router(app);

        let (status, body) = request_with_headers(
            router.clone(),
            Method::POST,
            "/QuickConnect/Initiate",
            TV_AUTHORIZATION,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK, "{body}");
        let initiated: Value = serde_json::from_str(&body)?;
        assert_eq!(initiated["Authenticated"], false);
        assert_eq!(initiated["DeviceId"], "tv-device-1");
        assert_eq!(initiated["DeviceName"], "Living Room TV");
        assert_eq!(initiated["AppName"], "Volt TV");
        let secret = initiated["Secret"].as_str().context("secret")?.to_string();
        let code = initiated["Code"].as_str().context("code")?.to_string();
        assert_eq!(code.len(), 6);

        // Not approved yet: polling says so and the secret cannot sign in.
        let (status, body) = request(
            router.clone(),
            Method::GET,
            &format!("/QuickConnect/Connect?secret={secret}"),
            None,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(serde_json::from_str::<Value>(&body)?["Authenticated"], false);
        let (status, _) = request(
            router.clone(),
            Method::POST,
            "/Users/AuthenticateWithQuickConnect",
            None,
            Some(json!({ "Secret": secret })),
        )
        .await?;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, body) = request(
            router.clone(),
            Method::POST,
            &format!("/QuickConnect/Authorize?code={code}"),
            Some(&token),
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "true");

        let (status, body) = request(
            router.clone(),
            Method::GET,
            &format!("/QuickConnect/Connect?Secret={secret}"),
            None,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(serde_json::from_str::<Value>(&body)?["Authenticated"], true);

        let (status, body) = request(
            router.clone(),
            Method::POST,
            "/Users/AuthenticateWithQuickConnect",
            None,
            Some(json!({ "Secret": secret })),
        )
        .await?;
        assert_eq!(status, StatusCode::OK, "{body}");
        let auth: Value = serde_json::from_str(&body)?;
        let tv_token = auth["AccessToken"].as_str().context("access token")?.to_string();
        assert_eq!(auth["User"]["Name"], "owner");
        assert_eq!(auth["SessionInfo"]["DeviceId"], "tv-device-1");

        // The new token works, and the secret is single-use.
        let (status, _) =
            request(router.clone(), Method::GET, "/Users/Me", Some(&tv_token), None).await?;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = request(
            router,
            Method::POST,
            "/Users/AuthenticateWithQuickConnect",
            None,
            Some(json!({ "Secret": secret })),
        )
        .await?;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        Ok(())
    })
    .await
}

/// Native apps get tokens to keep, where browsers get cookies.
#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_should_give_a_native_app_its_own_refresh_token() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let owner = owner_access_token(&app, "quick-connect-native-owner")?;
        let router = router(app);
        let device = json!({ "clientDeviceId": "tv-device-1", "name": "Apple TV", "platform": "tvos" });
        let graphql = |client: Option<String>, body: Value| {
            let router = router.clone();
            async move {
                let mut builder = Request::builder()
                    .method(Method::POST)
                    .uri("/graphql")
                    .header(CONTENT_TYPE, "application/json");
                if let Some(client) = client {
                    builder = builder.header("x-volt-client", client);
                }
                let response = router
                    .oneshot(builder.body(Body::from(serde_json::to_vec(&body)?))?)
                    .await?;
                assert!(response.headers().get(axum::http::header::SET_COOKIE).is_none()
                    || body["query"].as_str().is_some_and(|query| query.contains("requestClient")));
                let bytes = to_bytes(response.into_body(), usize::MAX).await?;
                Ok::<Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
            }
        };
        let approval = graphql(None, json!({
            "query": "mutation($i: ClientAuthorizationInput!) { requestClientAuthorization(input: $i) { clientToken } }",
            "variables": { "i": device },
        }))
        .await?;
        let client = approval["data"]["requestClientAuthorization"]["clientToken"]
            .as_str()
            .context("client token")?
            .to_string();
        let (_, body) = request_with_headers(
            router.clone(), Method::POST, "/QuickConnect/Initiate", TV_AUTHORIZATION, None,
        )
        .await?;
        let code: Value = serde_json::from_str(&body)?;
        let sign_in = json!({
            "query": "mutation($s: String!, $d: DeviceRegistrationInput!) { signInWithQuickConnect(secret: $s, device: $d) { accessToken refreshToken } }",
            "variables": { "s": code["Secret"], "d": device },
        });
        let early = graphql(Some(client.clone()), sign_in.clone()).await?;
        assert!(early["errors"].is_array(), "{early}");
        let approve = format!("/QuickConnect/Authorize?code={}", code["Code"].as_str().context("code")?);
        let (status, _) = request(router.clone(), Method::POST, &approve, Some(&owner), None).await?;
        assert_eq!(status, StatusCode::OK);
        let unapproved_client = graphql(None, sign_in.clone()).await?;
        assert_eq!(unapproved_client["errors"][0]["extensions"]["code"], "CLIENT_NOT_AUTHORIZED");
        let signed_in = graphql(Some(client.clone()), sign_in.clone()).await?;
        let refresh = &signed_in["data"]["signInWithQuickConnect"]["refreshToken"];
        assert!(refresh.is_string(), "{signed_in}");
        let refreshed = graphql(Some(client.clone()), json!({
            "query": "mutation($i: RefreshSessionInput!) { refreshSession(input: $i) { accessToken } }",
            "variables": { "i": { "refreshToken": refresh } },
        }))
        .await?;
        assert!(refreshed["data"]["refreshSession"]["accessToken"].is_string(), "{refreshed}");
        let twice = graphql(Some(client), sign_in).await?;
        assert!(twice["errors"].is_array(), "a code worked twice");
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_unknown_secret_and_code_are_not_found() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "quick-connect-unknown-owner")?;
        let router = router(app);
        let (status, _) = request(
            router.clone(),
            Method::GET,
            "/QuickConnect/Connect?secret=abc123",
            None,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = request(
            router,
            Method::POST,
            "/QuickConnect/Authorize?code=000000x",
            Some(&token),
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_routes_should_validate_required_values() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_routes_should_validate_required_values_case(config, expected_engine).await
    })
    .await
}

async fn quick_connect_routes_should_validate_required_values_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "quick-connect-validation-owner")?;
    let router = router(app);

    let (connect_status, _body) = request(
        router.clone(),
        Method::GET,
        "/QuickConnect/Connect",
        None,
        None,
    )
    .await?;
    assert_eq!(connect_status, StatusCode::BAD_REQUEST);

    let (authorize_status, _body) = request(
        router.clone(),
        Method::POST,
        "/QuickConnect/Authorize",
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(authorize_status, StatusCode::BAD_REQUEST);

    let (auth_status, _body) = request(
        router.clone(),
        Method::POST,
        "/Users/AuthenticateWithQuickConnect",
        None,
        Some(json!({ "Secret": "" })),
    )
    .await?;
    assert_eq!(auth_status, StatusCode::BAD_REQUEST);

    let (camel_auth_status, _body) = request(
        router,
        Method::POST,
        "/Users/AuthenticateWithQuickConnect",
        None,
        Some(json!({ "secret": "" })),
    )
    .await?;
    assert_eq!(camel_auth_status, StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_connect_authorize_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_authorize_should_require_authentication_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn quick_connect_authorize_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "quick-connect-owner")?;
    let router = router(app);

    let (unauthenticated, _body) = request(
        router.clone(),
        Method::POST,
        "/QuickConnect/Authorize?code=123456",
        None,
        None,
    )
    .await?;
    assert_eq!(unauthenticated, StatusCode::UNAUTHORIZED);

    let (authenticated, body) = request(
        router,
        Method::POST,
        "/QuickConnect/Authorize?code=123456",
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(authenticated, StatusCode::NOT_FOUND, "{body}");

    Ok(())
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(test_config(temp.path()), DatastoreEngine::Sqlite).await?;

    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL quick connect smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_quick_connect_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, DatastoreEngine::Postgres).await
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
