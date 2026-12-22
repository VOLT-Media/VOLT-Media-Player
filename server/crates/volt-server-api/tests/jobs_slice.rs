#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::jobs::graphql::{
    JOB_EVENT_HISTORY_QUERY, JOB_EVENTS_SUBSCRIPTION, LOAD_JOB_RUN_QUERY, LOAD_JOB_RUNS_QUERY,
    LOAD_JOBS_QUERY, RUN_JOB_NOW_MUTATION,
};
use volt_model::jobs::{JOB_RUN_QUEUED_TOPIC, JobRunQueued, JobRunState, JobTriggerKind};
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn admin_request(app: &Arc<App>, query: impl Into<String>) -> GraphqlRequest {
    GraphqlRequest::new(query).data(RequestActor {
        actor: app.system_actor(),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_queries_and_mutations_require_operations_permissions() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        jobs_queries_and_mutations_require_operations_permissions_case(config, expected_engine)
            .await
    })
    .await
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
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
        eprintln!("skipping PostgreSQL jobs smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_jobs_{}", uuid::Uuid::now_v7().simple());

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

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

async fn jobs_queries_and_mutations_require_operations_permissions_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());

    let anonymous = schema
        .execute(GraphqlRequest::new(
            r#"
            query {
              jobs {
                totalCount
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());

    let response = schema
        .execute(
            GraphqlRequest::new(RUN_JOB_NOW_MUTATION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "id": "operations.event_log_prune"
                })))
                .data(RequestActor {
                    actor: app.system_actor(),
                }),
        )
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["runJobNow"]["disposition"], "STARTED_NEW");
    assert_eq!(
        json["runJobNow"]["run"]["jobId"],
        "operations.event_log_prune"
    );
    assert_eq!(json["runJobNow"]["run"]["state"], "QUEUED");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn job_events_subscription_receives_run_queued_after_semantic_mutation() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        job_events_subscription_receives_run_queued_after_semantic_mutation_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn job_events_subscription_receives_run_queued_after_semantic_mutation_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());

    let mut stream = Box::pin(
        schema
            .clone()
            .execute_stream(admin_request(&app, JOB_EVENTS_SUBSCRIPTION)),
    );
    let next_response = listen(async move { stream.next().await }).await;

    let mutation = schema
        .execute(admin_request(&app, RUN_JOB_NOW_MUTATION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "id": "operations.event_log_prune"
            })),
        ))
        .await;
    assert!(mutation.errors.is_empty(), "{:?}", mutation.errors);
    let mutation_json = mutation.data.into_json()?;
    let run_id = mutation_json["runJobNow"]["run"]["id"]
        .as_str()
        .context("queued run id")?;
    assert_eq!(mutation_json["runJobNow"]["disposition"], "STARTED_NEW");
    assert_eq!(
        mutation_json["runJobNow"]["run"]["jobId"],
        "operations.event_log_prune"
    );
    assert_eq!(mutation_json["runJobNow"]["run"]["state"], "QUEUED");

    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("job event subscription response");
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["jobEvents"];
    assert_eq!(event["kind"], "JOB_RUN_QUEUED");
    assert!(event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(event["job"]["id"], "operations.event_log_prune");
    assert_eq!(event["job"]["registrationState"], "REGISTERED");
    assert_eq!(event["run"]["id"], run_id);
    assert_eq!(event["run"]["jobId"], "operations.event_log_prune");
    assert_eq!(event["run"]["state"], "QUEUED");
    assert_eq!(event["run"]["triggerKind"], "MANUAL");
    assert!(event["run"]["queuedAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(event["run"]["requester"]["isSystem"], true);

    let history_response = schema
        .execute(admin_request(&app, JOB_EVENT_HISTORY_QUERY).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "input": {
                    "afterSequence": 0,
                    "limit": 10,
                    "filter": {
                        "jobRunId": run_id
                    }
                }
            })),
        ))
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_events = history_json["jobEventHistory"]
        .as_array()
        .context("job event history")?;
    let history_event = history_events
        .iter()
        .find(|event| event["run"]["id"] == run_id)
        .context("replayed job run event")?;
    assert_eq!(history_event["kind"], "JOB_RUN_QUEUED");
    assert_eq!(history_event["sequence"], event["sequence"]);
    assert_eq!(history_event["job"]["id"], "operations.event_log_prune");
    assert_eq!(history_event["run"]["state"], "QUEUED");

    let event_log_entry = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 100)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == JOB_RUN_QUEUED_TOPIC)
        .context("job run queued event log entry")?;
    let queued: JobRunQueued = serde_json::from_value(event_log_entry.payload)?;
    assert_eq!(queued.job.id, "operations.event_log_prune");
    assert_eq!(queued.job.registration_state.as_str(), "registered");
    assert_eq!(queued.run.id, run_id);
    assert_eq!(queued.run.job_id, "operations.event_log_prune");
    assert_eq!(queued.run.state, JobRunState::Queued);
    assert_eq!(queued.run.trigger_kind, JobTriggerKind::Manual);
    assert!(queued.run.queued_at_ms > 0);
    assert_eq!(
        queued
            .run
            .requester
            .as_ref()
            .map(|requester| requester.is_system),
        Some(true)
    );

    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(JOB_RUN_QUEUED_TOPIC)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_queries_reject_limits_above_the_cap() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        jobs_queries_reject_limits_above_the_cap_case(config, expected_engine).await
    })
    .await
}

async fn jobs_queries_reject_limits_above_the_cap_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());

    let jobs_response = schema
        .execute(admin_request(&app, LOAD_JOBS_QUERY).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "page": { "limit": 501 }
            })),
        ))
        .await;
    assert!(!jobs_response.errors.is_empty());
    assert!(
        jobs_response.errors[0]
            .message
            .contains("limit must not exceed 500")
    );

    let runs_response = schema
        .execute(admin_request(&app, LOAD_JOB_RUNS_QUERY).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "page": { "limit": 501 }
            })),
        ))
        .await;
    assert!(!runs_response.errors.is_empty());
    assert!(
        runs_response.errors[0]
            .message
            .contains("limit must not exceed 500")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn job_run_query_is_visible_to_operators_and_hidden_from_anonymous_users() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        job_run_query_is_visible_to_operators_and_hidden_from_anonymous_users_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn job_run_query_is_visible_to_operators_and_hidden_from_anonymous_users_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());

    let mutation = schema
        .execute(
            GraphqlRequest::new(RUN_JOB_NOW_MUTATION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "id": "operations.event_log_prune"
                })))
                .data(RequestActor {
                    actor: app.system_actor(),
                }),
        )
        .await;
    assert!(mutation.errors.is_empty());
    let mutation_json = mutation.data.into_json()?;
    let run_id = mutation_json["runJobNow"]["run"]["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing job run id"))?
        .to_string();

    let operator = schema
        .execute(
            GraphqlRequest::new(LOAD_JOB_RUN_QUERY)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "id": run_id.clone()
                })))
                .data(RequestActor {
                    actor: app.system_actor(),
                }),
        )
        .await;
    assert!(operator.errors.is_empty());
    let operator_json = operator.data.into_json()?;
    assert_eq!(operator_json["jobRun"]["id"], run_id);
    assert_eq!(operator_json["jobRun"]["state"], "QUEUED");

    let anonymous = schema
        .execute(GraphqlRequest::new(LOAD_JOB_RUN_QUERY).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "id": run_id
            })),
        ))
        .await;
    assert!(!anonymous.errors.is_empty());
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
