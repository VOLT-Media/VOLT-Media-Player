#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use anyhow::{Context, Result, anyhow};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::personalization::graphql::{
    DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY, DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION,
    LOAD_DISPLAY_PREFERENCES_QUERY, SAVE_DISPLAY_PREFERENCES_MUTATION,
};
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_api::{build_router, build_schema};
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn graphql_request(
    app: &Arc<App>,
    actor: volt_server_core::authz::model::ActorContext,
    query: &str,
) -> GraphqlRequest {
    GraphqlRequest::new(query)
        .data(RequestActor { actor })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

#[tokio::test(flavor = "multi_thread")]
async fn display_preferences_should_return_defaults_and_accept_updates() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        exercise_display_preferences_case(config, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn display_preferences_graphql_updates_and_publishes_events() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        exercise_display_preferences_graphql_case(config, expected_engine).await
    })
    .await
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
        eprintln!(
            "skipping PostgreSQL display preferences smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_display_preferences_{}",
        uuid::Uuid::now_v7().simple()
    );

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

async fn exercise_display_preferences_graphql_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "display-prefs-graphql".to_string(),
            name: "Volt Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;
    let schema = build_schema(app.clone());

    let defaults_response = schema
        .execute(
            graphql_request(&app, actor.clone(), LOAD_DISPLAY_PREFERENCES_QUERY).variables(
                async_graphql::Variables::from_json(json!({
                    "displayPreferencesId": "home",
                    "client": "volt-web"
                })),
            ),
        )
        .await;
    assert!(
        defaults_response.errors.is_empty(),
        "{:?}",
        defaults_response.errors
    );
    let defaults_json = defaults_response.data.into_json()?;
    let defaults = &defaults_json["displayPreferences"];
    assert_eq!(defaults["displayPreferencesId"], "home");
    assert_eq!(defaults["client"], "volt-web");
    assert_eq!(defaults["sortBy"], "SortName");
    assert_eq!(defaults["sortOrder"], "Ascending");
    assert_eq!(defaults["showBackdrop"], true);
    assert_eq!(defaults["showSidebar"], true);
    assert_eq!(defaults["primaryImageHeight"], 250);
    assert_eq!(defaults["primaryImageWidth"], 250);
    assert_eq!(defaults["updatedAtMs"], 0);
    assert!(
        custom_pref(defaults, "homesection0").is_some_and(|value| value == "smalllibrarytiles")
    );
    assert!(
        custom_pref(defaults, "enableNextVideoInfoOverlay").is_some_and(|value| value == "true")
    );

    let mut stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(json!({
                "filter": {
                    "displayPreferencesId": "home",
                    "client": "volt-web"
                }
            })),
        ),
    ));
    let next_event = listen(async move { stream.next().await }).await;

    let update_response = schema
        .execute(
            graphql_request(&app, actor.clone(), SAVE_DISPLAY_PREFERENCES_MUTATION).variables(
                async_graphql::Variables::from_json(json!({
                    "input": {
                        "displayPreferencesId": "home",
                        "client": "volt-web",
                        "sortBy": "DateCreated",
                        "sortOrder": "Descending",
                        "showBackdrop": false,
                        "showSidebar": false,
                        "customPrefs": [
                            { "key": "homesection0", "value": "latestmedia" },
                            { "key": "gridDensity", "value": "compact" }
                        ]
                    }
                })),
            ),
        )
        .await;
    assert!(
        update_response.errors.is_empty(),
        "{:?}",
        update_response.errors
    );
    let update_json = update_response.data.into_json()?;
    let updated = &update_json["saveDisplayPreferences"];
    assert_eq!(updated["displayPreferencesId"], "home");
    assert_eq!(updated["client"], "volt-web");
    assert_eq!(updated["sortBy"], "DateCreated");
    assert_eq!(updated["sortOrder"], "Descending");
    assert_eq!(updated["showBackdrop"], false);
    assert_eq!(updated["showSidebar"], false);
    assert!(updated["updatedAtMs"].as_u64().unwrap_or_default() > 0);
    assert!(custom_pref(updated, "homesection0").is_some_and(|value| value == "latestmedia"));
    assert!(custom_pref(updated, "gridDensity").is_some_and(|value| value == "compact"));
    assert!(
        custom_pref(updated, "enableNextVideoInfoOverlay").is_some_and(|value| value == "true")
    );

    let event_response = tokio::time::timeout(std::time::Duration::from_secs(2), next_event)
        .await??
        .context("display preferences event")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["displayPreferencesEvents"];
    assert!(event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    let event_sequence = event["sequence"].clone();
    let event_preferences = &event["preferences"];
    assert_eq!(event_preferences["displayPreferencesId"], "home");
    assert_eq!(event_preferences["client"], "volt-web");
    assert_eq!(event_preferences["sortBy"], "DateCreated");
    assert_eq!(event_preferences["sortOrder"], "Descending");
    assert_eq!(event_preferences["showBackdrop"], false);
    assert_eq!(event_preferences["showSidebar"], false);
    assert!(
        event_preferences["updatedAtMs"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    assert!(custom_pref(event_preferences, "gridDensity").is_some_and(|value| value == "compact"));

    let history_response = schema
        .execute(
            graphql_request(&app, actor.clone(), DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY)
                .variables(async_graphql::Variables::from_json(json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 10,
                        "filter": {
                            "displayPreferencesId": "home",
                            "client": "volt-web"
                        }
                    }
                }))),
        )
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_events = history_json["displayPreferencesEventHistory"]
        .as_array()
        .context("display preferences event history")?;
    let history_event = history_events
        .iter()
        .find(|event| event["sequence"] == event_sequence)
        .context("replayed display preferences event")?;
    assert_eq!(history_event["preferences"]["displayPreferencesId"], "home");
    assert_eq!(history_event["preferences"]["sortBy"], "DateCreated");
    assert_eq!(history_event["preferences"]["showSidebar"], false);

    let persisted_response = schema
        .execute(
            graphql_request(&app, actor, LOAD_DISPLAY_PREFERENCES_QUERY).variables(
                async_graphql::Variables::from_json(json!({
                    "displayPreferencesId": "home",
                    "client": "volt-web"
                })),
            ),
        )
        .await;
    assert!(
        persisted_response.errors.is_empty(),
        "{:?}",
        persisted_response.errors
    );
    let persisted_json = persisted_response.data.into_json()?;
    let persisted = &persisted_json["displayPreferences"];
    assert_eq!(persisted["sortBy"], "DateCreated");
    assert_eq!(persisted["sortOrder"], "Descending");
    assert_eq!(persisted["showBackdrop"], false);
    assert_eq!(persisted["showSidebar"], false);
    assert!(custom_pref(persisted, "homesection0").is_some_and(|value| value == "latestmedia"));
    assert!(
        custom_pref(persisted, "enableNextVideoInfoOverlay").is_some_and(|value| value == "true")
    );
    Ok(())
}

async fn exercise_display_preferences_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));
    let auth = authenticate_by_name(&router).await?;
    let token = auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing access token"))?;
    let user_id = auth["User"]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing user id"))?;

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/DisplayPreferences/home?client=Jellyfin%20Web")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let missing_client = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/DisplayPreferences/home?userId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_client.status(), StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/DisplayPreferences/home?userId={user_id}&client=Jellyfin%20Web"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let preferences: Value = serde_json::from_slice(&body)?;
    assert_eq!(
        preferences["Id"].as_str(),
        Some("d807cd28-a0ec-0943-8479-27aac34d1c56")
    );
    assert_eq!(preferences["Client"].as_str(), Some("Jellyfin Web"));
    assert_eq!(preferences["SortBy"].as_str(), Some("SortName"));
    assert_eq!(preferences["SortOrder"].as_str(), Some("Ascending"));
    assert_eq!(preferences["ShowBackdrop"], true);
    assert_eq!(preferences["ShowSidebar"], true);
    assert_eq!(preferences["PrimaryImageHeight"], 250);
    assert_eq!(preferences["PrimaryImageWidth"], 250);
    assert_eq!(
        preferences["CustomPrefs"]["homesection0"].as_str(),
        Some("smalllibrarytiles")
    );
    assert_eq!(preferences["CustomPrefs"]["latestmedia"].as_str(), None);
    assert_eq!(
        preferences["CustomPrefs"]["enableNextVideoInfoOverlay"].as_str(),
        Some("true")
    );

    let update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/DisplayPreferences/home?userId={user_id}&client=Jellyfin%20Web"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "id": "home",
                    "sortBy": "DateCreated",
                    "sortOrder": "Descending",
                    "showBackdrop": false,
                    "customPrefs": {
                        "homesection0": "latestmedia"
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(update.status(), StatusCode::NO_CONTENT);

    let persisted_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/DisplayPreferences/home?userId={user_id}&client=Jellyfin%20Web"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(persisted_response.status(), StatusCode::OK);
    let persisted_body = to_bytes(persisted_response.into_body(), 64 * 1024).await?;
    let persisted: Value = serde_json::from_slice(&persisted_body)?;
    assert_eq!(
        persisted["Id"].as_str(),
        Some("d807cd28-a0ec-0943-8479-27aac34d1c56")
    );
    assert_eq!(persisted["SortBy"].as_str(), Some("DateCreated"));
    assert_eq!(persisted["SortOrder"].as_str(), Some("Descending"));
    assert_eq!(persisted["ShowBackdrop"], false);
    assert_eq!(
        persisted["CustomPrefs"]["homesection0"].as_str(),
        Some("latestmedia")
    );
    assert_eq!(
        persisted["CustomPrefs"]["enableNextVideoInfoOverlay"].as_str(),
        Some("true")
    );

    Ok(())
}

fn custom_pref<'a>(preferences: &'a Value, key: &str) -> Option<&'a str> {
    preferences["customPrefs"]
        .as_array()?
        .iter()
        .find(|entry| entry["key"].as_str() == Some(key))
        .and_then(|entry| entry["value"].as_str())
}

async fn authenticate_by_name(router: &axum::Router) -> Result<Value> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="display-prefs", Version="10.10.0""#,
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": "owner",
                    "Pw": "secret-password"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
