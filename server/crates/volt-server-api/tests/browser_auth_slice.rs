mod support;

use std::future::Future;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_HEADERS, ACCESS_CONTROL_REQUEST_METHOD,
    AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, SET_COOKIE,
};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn test_router_with_config(config: AppConfig) -> Result<(Arc<App>, axum::Router)> {
    let app = Arc::new(App::new(config)?);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4700,
    ))));
    let router = support::with_approved_client(&app, router)?;
    Ok((app, router))
}

fn assert_datastore_engine(app: &App, expected_engine: DatastoreEngine) {
    assert_eq!(app.datastore().engine(), expected_engine);
}

async fn post_graphql(
    router: &axum::Router,
    body: Value,
    headers: Vec<(&'static str, String)>,
) -> Result<(StatusCode, axum::http::HeaderMap, Value)> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/graphql")
        .header(CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX).await?;
    let json = serde_json::from_slice::<Value>(&bytes)?;
    Ok((status, headers, json))
}

fn response_cookie(headers: &axum::http::HeaderMap) -> Result<String> {
    Ok(headers
        .get(SET_COOKIE)
        .ok_or_else(|| anyhow::anyhow!("missing Set-Cookie header"))?
        .to_str()?
        .to_string())
}

fn cookie_pair(set_cookie: &str) -> String {
    set_cookie
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_auth_flow_sets_rotates_and_clears_refresh_cookie() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_flow",
        "browser auth flow",
        |config, expected_engine| async move {
            browser_auth_flow_sets_rotates_and_clears_refresh_cookie_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn browser_auth_flow_sets_rotates_and_clears_refresh_cookie_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let (status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation SignInBrowser($input: SignInInput!) {
                signInBrowser(input: $input) {
                  viewer {
                    username
                  }
                  session {
                    id
                  }
                  accessToken
                  accessTokenExpiresAtMs
                }
              }
            "#,
            "variables": {
                "input": {
                    "username": "owner",
                    "password": "secret-password",
                    "device": {
                        "clientDeviceId": "volt-web-browser",
                        "name": "Volt Browser",
                        "platform": "web"
                    }
                }
            }
        }),
        Vec::new(),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    assert_eq!(json["data"]["signInBrowser"]["viewer"]["username"], "owner");
    let first_access = json["data"]["signInBrowser"]["accessToken"]
        .as_str()
        .expect("access token")
        .to_string();
    let sign_in_cookie = response_cookie(&headers)?;
    assert!(sign_in_cookie.contains("volt_refresh_token="));
    assert!(sign_in_cookie.contains("HttpOnly"));
    assert!(sign_in_cookie.contains("SameSite=Strict"));
    // Persistent, so closing the browser keeps the viewer signed in.
    assert!(sign_in_cookie.contains("Max-Age=15552000"));

    let (_, _, viewer_json) = post_graphql(
        &router,
        json!({
            "query": r#"
              query {
                viewer {
                  username
                }
              }
            "#
        }),
        vec![(AUTHORIZATION.as_str(), format!("Bearer {first_access}"))],
    )
    .await?;
    assert_eq!(viewer_json["data"]["viewer"]["username"], "owner");

    let (status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation RefreshBrowserSession {
                refreshBrowserSession {
                  viewer {
                    username
                  }
                  accessToken
                }
              }
            "#
        }),
        vec![(COOKIE.as_str(), cookie_pair(&sign_in_cookie))],
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    let refreshed_access = json["data"]["refreshBrowserSession"]["accessToken"]
        .as_str()
        .expect("refreshed access token")
        .to_string();
    assert_ne!(refreshed_access, first_access);
    let refresh_cookie = response_cookie(&headers)?;
    assert!(refresh_cookie.contains("volt_refresh_token="));
    assert_ne!(cookie_pair(&refresh_cookie), cookie_pair(&sign_in_cookie));

    let (_, _, refreshed_viewer_json) = post_graphql(
        &router,
        json!({
            "query": r#"
              query {
                viewer {
                  username
                }
              }
            "#
        }),
        vec![(AUTHORIZATION.as_str(), format!("Bearer {refreshed_access}"))],
    )
    .await?;
    assert_eq!(refreshed_viewer_json["data"]["viewer"]["username"], "owner");

    let (status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation SignOutBrowser {
                signOutBrowser
              }
            "#
        }),
        vec![
            (AUTHORIZATION.as_str(), format!("Bearer {refreshed_access}")),
            (COOKIE.as_str(), cookie_pair(&refresh_cookie)),
        ],
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    assert_eq!(json["data"]["signOutBrowser"], true);
    let clear_cookie = response_cookie(&headers)?;
    assert!(clear_cookie.contains("volt_refresh_token="));
    assert!(clear_cookie.contains("Max-Age=0"));
    assert!(
        app.authenticate_access_token(&refreshed_access, false)
            .is_err()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_browser_session_requires_cookie() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_refresh_cookie",
        "browser refresh cookie error",
        |config, expected_engine| async move {
            refresh_browser_session_requires_cookie_case(config, expected_engine).await
        },
    )
    .await
}

async fn refresh_browser_session_requires_cookie_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let (status, _headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation RefreshBrowserSession {
                refreshBrowserSession {
                  accessToken
                }
              }
            "#
        }),
        Vec::new(),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["errors"][0]["message"],
        Value::String("browser refresh cookie is missing".to_string())
    );
    assert_eq!(
        json["errors"][0]["extensions"]["code"],
        Value::String("UNAUTHENTICATED".to_string())
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_access_token_returns_structured_unauthenticated_error() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_invalid_token",
        "browser invalid access token",
        |config, expected_engine| async move {
            invalid_access_token_returns_structured_unauthenticated_error_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn invalid_access_token_returns_structured_unauthenticated_error_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let (status, _headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              query {
                viewer {
                  username
                }
              }
            "#
        }),
        vec![(
            AUTHORIZATION.as_str(),
            "Bearer not-a-real-token".to_string(),
        )],
    )
    .await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        json["errors"][0]["extensions"]["code"],
        Value::String("UNAUTHENTICATED".to_string())
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn graphql_endpoint_emits_explicit_cors_headers_for_allowed_dev_origin() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_cors",
        "browser GraphQL CORS",
        |config, expected_engine| async move {
            graphql_endpoint_emits_explicit_cors_headers_for_allowed_dev_origin_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn graphql_endpoint_emits_explicit_cors_headers_for_allowed_dev_origin_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/graphql")
                .header(ORIGIN, "http://localhost:5173")
                .header(ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(ACCESS_CONTROL_REQUEST_HEADERS, "content-type,authorization")
                .body(Body::empty())?,
        )
        .await?;

    assert!(response.status().is_success());
    assert_eq!(
        response.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN),
        Some(&axum::http::HeaderValue::from_static(
            "http://localhost:5173"
        ))
    );
    assert_eq!(
        response.headers().get(ACCESS_CONTROL_ALLOW_CREDENTIALS),
        Some(&axum::http::HeaderValue::from_static("true"))
    );
    let allow_methods = response
        .headers()
        .get(ACCESS_CONTROL_ALLOW_METHODS)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(allow_methods.contains("POST"));
    let allow_headers = response
        .headers()
        .get(ACCESS_CONTROL_ALLOW_HEADERS)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    assert!(allow_headers.contains("content-type"));
    assert!(allow_headers.contains("authorization"));

    // Some addresses are used with other methods than the browser's plain ones, which
    // browsers only send after asking.
    for (address, method) in [
        ("/artwork/items/1/primary", "PUT"),
        ("/Playlists/1/Items", "DELETE"),
        ("/graphql", "GET"),
    ] {
        for (origin, allowed) in [("http://localhost:5173", true), ("https://example.com", false)] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("OPTIONS")
                        .uri(address)
                        .header(ORIGIN, origin)
                        .header(ACCESS_CONTROL_REQUEST_METHOD, method)
                        .header(ACCESS_CONTROL_REQUEST_HEADERS, "authorization")
                        .body(Body::empty())?,
                )
                .await?;
            let methods = response
                .headers()
                .get(ACCESS_CONTROL_ALLOW_METHODS)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            assert!(methods.split(',').any(|name| name.trim() == method), "{method}: {methods}");
            let origin_is_allowed = response.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN);
            assert_eq!(origin_is_allowed, allowed, "{method} {address} from {origin}");
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn token_pair_sign_in_remains_available_without_browser_cookie_side_effects() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_token_pair",
        "browser token pair sign in",
        |config, expected_engine| async move {
            token_pair_sign_in_remains_available_without_browser_cookie_side_effects_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn token_pair_sign_in_remains_available_without_browser_cookie_side_effects_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let (status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation SignIn($input: SignInInput!) {
                signIn(input: $input) {
                  accessToken
                  refreshToken
                }
              }
            "#,
            "variables": {
                "input": {
                    "username": "owner",
                    "password": "secret-password",
                    "device": {
                        "clientDeviceId": "native-1",
                        "name": "Native Device",
                        "platform": "android"
                    }
                }
            }
        }),
        Vec::new(),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    assert!(json["data"]["signIn"]["refreshToken"].is_string());
    assert!(headers.get(SET_COOKIE).is_none());

    let access_token = json["data"]["signIn"]["accessToken"]
        .as_str()
        .expect("access token");
    assert!(app.authenticate_access_token(access_token, false).is_ok());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_password_change_rotates_cookie_and_access_token() -> Result<()> {
    run_datastore_case(
        "volt_api_browser_auth_password_change",
        "browser password change",
        |config, expected_engine| async move {
            browser_password_change_rotates_cookie_and_access_token_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn browser_password_change_rotates_cookie_and_access_token_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = test_router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let (_status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation SignInBrowser($input: SignInInput!) {
                signInBrowser(input: $input) {
                  accessToken
                }
              }
            "#,
            "variables": {
                "input": {
                    "username": "owner",
                    "password": "secret-password",
                    "device": {
                        "clientDeviceId": "volt-web-browser",
                        "name": "Volt Browser",
                        "platform": "web"
                    }
                }
            }
        }),
        Vec::new(),
    )
    .await?;
    let original_access = json["data"]["signInBrowser"]["accessToken"]
        .as_str()
        .expect("access token")
        .to_string();
    let original_cookie = response_cookie(&headers)?;

    let (status, headers, json) = post_graphql(
        &router,
        json!({
            "query": r#"
              mutation ChangeMyPassword($input: ChangeMyPasswordInput!) {
                changeMyPassword(input: $input) {
                  accessToken
                }
              }
            "#,
            "variables": {
                "input": {
                    "currentPassword": "secret-password",
                    "newPassword": "next-password"
                }
            }
        }),
        vec![
            (AUTHORIZATION.as_str(), format!("Bearer {original_access}")),
            (COOKIE.as_str(), cookie_pair(&original_cookie)),
        ],
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert!(json["errors"].is_null(), "unexpected errors: {json}");
    let next_access = json["data"]["changeMyPassword"]["accessToken"]
        .as_str()
        .expect("next access token")
        .to_string();
    assert_ne!(next_access, original_access);
    let rotated_cookie = response_cookie(&headers)?;
    assert_ne!(cookie_pair(&rotated_cookie), cookie_pair(&original_cookie));
    assert!(
        app.authenticate_access_token(&original_access, false)
            .is_err()
    );
    assert!(app.authenticate_access_token(&next_access, false).is_ok());
    Ok(())
}

async fn run_datastore_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    run(test_config(temp.path()), DatastoreEngine::Sqlite).await?;
    run_postgres_case(schema_prefix, skip_label, run).await
}

async fn run_postgres_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: FnOnce(AppConfig, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL {skip_label} smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("{schema_prefix}_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        run(config, DatastoreEngine::Postgres).await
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
