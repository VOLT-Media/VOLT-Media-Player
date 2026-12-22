// Shared by several test binaries; each uses a different subset.
#![allow(dead_code)]

use anyhow::{Context, Result};
use std::future::Future;
use tempfile::tempdir;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

pub fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

pub fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

pub async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(
        test_config(temp.path()),
        temp.path().to_path_buf(),
        DatastoreEngine::Sqlite,
    )
    .await?;
    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL library compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_library_compat_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path().to_path_buf(), DatastoreEngine::Postgres).await
    }
    .await;

    drop_schema(&admin_pool, &schema)
        .await
        .context("drop postgres test schema")?;

    result
}

/// The app's background work can still be using the tables when a test ends.
/// PostgreSQL then stops one side with a deadlock error, which asks for another try.
async fn drop_schema(pool: &sqlx::PgPool, schema: &str) -> sqlx::Result<()> {
    const DEADLOCK: &str = "40P01";
    let mut tries_left = 5;
    loop {
        let dropped = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE"
        )))
        .execute(pool)
        .await;
        match dropped {
            Err(error)
                if tries_left > 0
                    && error
                        .as_database_error()
                        .and_then(|error| error.code())
                        .as_deref()
                        == Some(DEADLOCK) =>
            {
                tries_left -= 1;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            other => return other.map(|_| ()),
        }
    }
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

/// Authorises a test client the way a trusted loopback client would be, returning
/// the client token to send as `X-Volt-Client`.
#[allow(dead_code)]
pub fn approved_client_token(app: &App) -> Result<String> {
    use volt_server_core::clients::model::ClientAuthorizationRequestCommand;

    let outcome = app.request_client_authorization_with_action(
        &app.system_action_context(),
        ClientAuthorizationRequestCommand {
            client_device_id: format!("test-client-{}", uuid::Uuid::now_v7()),
            name: "Test client".to_string(),
            platform: "test".to_string(),
            request_is_remote: false,
            request_is_local: true,
            remote_address: Some("127.0.0.1".to_string()),
            presented_token: None,
        },
    )?;
    outcome
        .client_token
        .context("loopback test client was not auto-approved")
}

/// Wraps a router so every request carries an approved client token, as an
/// authorised Volt client would. Requests that already set `X-Volt-Client` keep it.
pub fn with_approved_client(app: &App, router: axum::Router) -> Result<axum::Router> {
    let token = axum::http::HeaderValue::from_str(&approved_client_token(app)?)?;
    Ok(router.layer(axum::middleware::map_request(
        move |mut request: axum::extract::Request| {
            let token = token.clone();
            async move {
                request
                    .headers_mut()
                    .entry("x-volt-client")
                    .or_insert(token);
                request
            }
        },
    )))
}
