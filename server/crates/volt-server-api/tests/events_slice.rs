#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::projection::event::{
    ADMIN_EVENTS_SUBSCRIPTION, CLIENT_INVALIDATION_HISTORY_QUERY,
    CLIENT_INVALIDATIONS_SUBSCRIPTION, EVENT_HISTORY_QUERY,
};
use volt_model::events::topic::EventTopic;
use volt_model::identity::access::AssignableRole;
use volt_model::library::LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC;
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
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
    actor: ActorContext,
    query: impl Into<String>,
) -> GraphqlRequest {
    GraphqlRequest::new(query)
        .data(RequestActor { actor })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

fn owner_actor(app: &Arc<App>) -> Result<ActorContext> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "events-graphql".to_string(),
            name: "Events GraphQL".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&auth.access_token, false)
}

fn viewer_actor(app: &Arc<App>) -> Result<ActorContext> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "events-viewer-graphql".to_string(),
            name: "Events Viewer GraphQL".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&auth.access_token, false)
}

#[tokio::test(flavor = "multi_thread")]
async fn event_history_returns_bounded_events_after_sequence() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        event_history_returns_bounded_events_after_sequence_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL events GraphQL smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_events_{}", uuid::Uuid::now_v7().simple());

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
    let mut url = url::Url::parse(raw_url)?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-c search_path={schema}"));
    Ok(url.to_string())
}

async fn event_history_returns_bounded_events_after_sequence_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = owner_actor(&app)?;

    let first = app
        .datastore()
        .event_log_store()
        .insert_event(
            "library.root_added",
            None,
            &serde_json::json!({ "name": "Movies" }),
        )
        .await?;
    let second = app
        .datastore()
        .event_log_store()
        .insert_event(
            "playback.started",
            None,
            &serde_json::json!({ "itemRef": "movie:arrival" }),
        )
        .await?;
    let third = app
        .datastore()
        .event_log_store()
        .insert_event(
            "playback.progress",
            None,
            &serde_json::json!({ "positionMs": 10_000 }),
        )
        .await?;

    let response = schema
        .execute(graphql_request(&app, actor, EVENT_HISTORY_QUERY).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "input": {
                    "afterSequence": first.sequence,
                    "limit": 1
                }
            })),
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let events = json["eventHistory"].as_array().context("event history")?;

    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], second.id.to_string());
    assert_eq!(events[0]["topic"], second.topic.0);
    assert_eq!(events[0]["sequence"], second.sequence);
    assert!(third.sequence > second.sequence);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_event_subscription_documents_receive_live_events() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        shared_event_subscription_documents_receive_live_events_case(config, expected_engine).await
    })
    .await
}

async fn shared_event_subscription_documents_receive_live_events_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let admin_actor = owner_actor(&app)?;
    let viewer_actor = viewer_actor(&app)?;

    let mut admin_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        admin_actor,
        ADMIN_EVENTS_SUBSCRIPTION,
    )));
    let admin_next = tokio::spawn(async move { admin_stream.next().await });

    let mut invalidation_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        viewer_actor,
        CLIENT_INVALIDATIONS_SUBSCRIPTION,
    )));
    let invalidation_next = listen(async move { invalidation_stream.next().await }).await;

    let published = app.event_bus().publish(
        EventTopic::new("library.root_added"),
        serde_json::json!({ "name": "Movies" }),
    )?;

    let admin_response = tokio::time::timeout(std::time::Duration::from_secs(2), admin_next)
        .await??
        .context("admin event subscription response")?;
    assert!(
        admin_response.errors.is_empty(),
        "{:?}",
        admin_response.errors
    );
    let admin_json = admin_response.data.into_json()?;
    let event = &admin_json["events"];
    assert_eq!(event["id"], published.id.to_string());
    assert_eq!(event["topic"], published.topic.0);
    assert_eq!(event["sequence"], published.sequence);
    let payload = event["payloadJson"]
        .as_str()
        .context("event payload JSON")?;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(payload)?,
        serde_json::json!({ "name": "Movies" })
    );

    let invalidation_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), invalidation_next)
            .await??
            .context("client invalidation subscription response")?;
    assert!(
        invalidation_response.errors.is_empty(),
        "{:?}",
        invalidation_response.errors
    );
    let invalidation_json = invalidation_response.data.into_json()?;
    let invalidation = &invalidation_json["clientInvalidations"];
    assert_eq!(invalidation["sequence"], published.sequence);
    assert_eq!(
        invalidation["scopes"],
        serde_json::json!(["LIBRARY", "LIBRARY_ROOTS"])
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn client_invalidation_history_is_available_to_regular_users_without_raw_events() -> Result<()>
{
    run_datastore_case(|config, expected_engine| async move {
        client_invalidation_history_is_available_to_regular_users_without_raw_events_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn client_invalidation_history_is_available_to_regular_users_without_raw_events_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = viewer_actor(&app)?;

    let first = app
        .datastore()
        .event_log_store()
        .insert_event(
            "library.root_added",
            None,
            &serde_json::json!({ "name": "Movies" }),
        )
        .await?;
    let artifact = app
        .datastore()
        .event_log_store()
        .insert_event(
            LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC,
            None,
            &serde_json::json!({ "rootId": "root-1" }),
        )
        .await?;
    app.datastore()
        .event_log_store()
        .insert_event(
            "jobs.scan_started",
            None,
            &serde_json::json!({ "rootId": "root-1" }),
        )
        .await?;

    let raw_response = schema
        .execute(graphql_request(&app, actor.clone(), EVENT_HISTORY_QUERY))
        .await;
    assert!(
        !raw_response.errors.is_empty(),
        "regular users should not read raw event history"
    );

    let invalidation_response = schema
        .execute(
            graphql_request(&app, actor, CLIENT_INVALIDATION_HISTORY_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": first.sequence - 1,
                        "limit": 10
                    }
                })),
            ),
        )
        .await;
    assert!(
        invalidation_response.errors.is_empty(),
        "{:?}",
        invalidation_response.errors
    );
    let json = invalidation_response.data.into_json()?;
    let invalidations = json["clientInvalidationHistory"]
        .as_array()
        .context("client invalidation history")?;

    assert_eq!(invalidations.len(), 2);
    assert_eq!(invalidations[0]["sequence"], first.sequence);
    assert_eq!(
        invalidations[0]["scopes"],
        serde_json::json!(["LIBRARY", "LIBRARY_ROOTS"])
    );
    assert_eq!(invalidations[1]["sequence"], artifact.sequence);
    assert_eq!(
        invalidations[1]["scopes"],
        serde_json::json!(["LIBRARY", "ARTIFACTS"])
    );

    Ok(())
}
