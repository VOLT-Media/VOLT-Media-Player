use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::identity::graphql::{
    LOAD_CURRENT_SESSION_QUERY, REFRESH_SESSION_MUTATION, SESSION_EVENTS_SUBSCRIPTION,
    SIGN_OUT_MUTATION,
};
use volt_model::identity::events::{
    SESSION_REFRESHED_TOPIC, SESSION_REVOKED_TOPIC, SessionRefreshed,
};
use volt_model::identity::ids::SessionId;
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const NATIVE_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/native/volt-client-native/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/identity/graphql.rs")
);
const WASM_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/wasm/volt-client-wasm/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/identity/graphql.rs")
);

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

fn extract_client_graphql_operation<'a>(source: &'a str, operation_name: &str) -> Result<&'a str> {
    let query_marker = format!("query {operation_name} ");
    let query_marker_with_vars = format!("query {operation_name}(");
    let mutation_marker = format!("mutation {operation_name} ");
    let mutation_marker_with_vars = format!("mutation {operation_name}(");
    let operation_start = source
        .find(&query_marker)
        .or_else(|| source.find(&query_marker_with_vars))
        .or_else(|| source.find(&mutation_marker))
        .or_else(|| source.find(&mutation_marker_with_vars))
        .with_context(|| format!("find GraphQL operation {operation_name}"))?;
    let raw_start = source[..operation_start]
        .rfind("r#\"")
        .with_context(|| format!("find raw string start for {operation_name}"))?
        + 3;
    let raw_end = source[operation_start..]
        .find("\"#")
        .map(|offset| operation_start + offset)
        .with_context(|| format!("find raw string end for {operation_name}"))?;
    Ok(&source[raw_start..raw_end])
}

async fn execute_client_operation(
    app: &Arc<App>,
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    source_label: &str,
    source: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    let operation = extract_client_graphql_operation(source, operation_name)?;
    let response = schema
        .execute(
            graphql_request(app, actor.clone(), operation)
                .variables(async_graphql::Variables::from_json(variables)),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "{source_label} client identity operation {operation_name} failed: {:?}",
            response.errors
        );
    }
    response
        .data
        .into_json()
        .with_context(|| format!("serialize {source_label} {operation_name} response"))
}

async fn assert_identity_client_queries_execute(
    app: &Arc<App>,
    schema: &volt_server_api::VoltSchema,
    owner: &SignedInOwner,
    device_id: &str,
) -> Result<()> {
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadOwnerBootstrapStatus",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadViewer",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadOwnerBootstrapStatus",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadViewer",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadAuthProviders",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadUsers",
        serde_json::json!({}),
    )
    .await?;
    execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadUser",
        serde_json::json!({ "id": owner.user_id }),
    )
    .await?;
    let sessions_json = execute_client_operation(
        app,
        schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadSessions",
        serde_json::json!({}),
    )
    .await?;
    let session = sessions_json["sessions"]
        .as_array()
        .and_then(|sessions| {
            sessions
                .iter()
                .find(|session| session["id"] == owner.session_id.to_string())
        })
        .context("owner session from wasm LoadSessions")?;
    assert_eq!(session["deviceId"], device_id);
    assert_eq!(session["device"]["id"], device_id);
    assert_eq!(session["device"]["name"], "Owner Web");
    assert_eq!(session["device"]["platform"], "web");
    Ok(())
}

struct SignedInOwner {
    actor: ActorContext,
    refresh_token: String,
    session_id: SessionId,
    user_id: String,
}

fn signed_in_owner(app: &Arc<App>) -> Result<SignedInOwner> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "identity-session-graphql".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;
    Ok(SignedInOwner {
        actor,
        refresh_token: auth.refresh_token,
        session_id: auth.session.id,
        user_id: auth.viewer.profile.id.to_string(),
    })
}

#[tokio::test]
async fn session_graphql_actions_emit_typed_events() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        session_graphql_actions_emit_typed_events_case(config, expected_engine).await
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
            "skipping PostgreSQL identity session GraphQL smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_identity_sessions_{}",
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

async fn session_graphql_actions_emit_typed_events_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let owner = signed_in_owner(&app)?;
    let session_id_text = owner.session_id.to_string();
    let device_id_text = owner
        .actor
        .device_id()
        .context("owner device id")?
        .to_string();

    let query_response = schema
        .execute(graphql_request(
            &app,
            owner.actor.clone(),
            LOAD_CURRENT_SESSION_QUERY,
        ))
        .await;
    assert!(
        query_response.errors.is_empty(),
        "{:?}",
        query_response.errors
    );
    let query_json = query_response.data.into_json()?;
    assert_eq!(query_json["session"]["id"], session_id_text);
    assert_eq!(query_json["session"]["userId"], owner.user_id);
    assert_eq!(query_json["session"]["deviceId"], device_id_text);
    assert_eq!(query_json["session"]["authentication"], "LOCAL_PASSWORD");
    assert_eq!(query_json["session"]["revoked"], false);
    assert_eq!(query_json["session"]["device"]["id"], device_id_text);
    assert_eq!(query_json["session"]["device"]["name"], "Owner Web");
    assert_eq!(query_json["session"]["device"]["platform"], "web");

    assert_identity_client_queries_execute(&app, &schema, &owner, &device_id_text).await?;

    let mut raw_event_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        owner.actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let raw_event_next = tokio::spawn(async move { raw_event_stream.next().await });
    tokio::task::yield_now().await;

    let mut refreshed_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, owner.actor.clone(), SESSION_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "sessionId": session_id_text.clone() }
            })),
        ),
    ));
    let refreshed_event_next = tokio::spawn(async move { refreshed_event_stream.next().await });
    tokio::task::yield_now().await;

    let mut current_session_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, owner.actor.clone(), SESSION_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "currentSessionOnly": true }
            })),
        ),
    ));
    let current_session_event_next =
        tokio::spawn(async move { current_session_event_stream.next().await });
    tokio::task::yield_now().await;

    let refresh_response = schema
        .execute(
            graphql_request(&app, owner.actor.clone(), REFRESH_SESSION_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "refreshToken": owner.refresh_token.clone()
                    }
                })),
            ),
        )
        .await;
    assert!(
        refresh_response.errors.is_empty(),
        "{:?}",
        refresh_response.errors
    );
    let refresh_json = refresh_response.data.into_json()?;
    assert_eq!(
        refresh_json["refreshSession"]["session"]["id"],
        session_id_text
    );
    assert_eq!(
        refresh_json["refreshSession"]["session"]["authentication"],
        "LOCAL_PASSWORD"
    );

    let refreshed_event_response =
        tokio::time::timeout(Duration::from_secs(2), refreshed_event_next)
            .await??
            .context("typed session refreshed event response")?;
    assert!(refreshed_event_response.errors.is_empty());
    let refreshed_event_json = refreshed_event_response.data.into_json()?;
    let refreshed_event = &refreshed_event_json["sessionEvents"];
    let refreshed_sequence = refreshed_event["sequence"]
        .as_u64()
        .context("refreshed session event sequence")?;
    assert!(refreshed_sequence > 0);
    assert!(refreshed_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(refreshed_event["eventKind"], "REFRESHED");
    assert_eq!(refreshed_event["userId"], owner.user_id);
    assert_eq!(refreshed_event["sessionId"], session_id_text);
    assert_eq!(refreshed_event["session"]["id"], session_id_text);
    assert_eq!(refreshed_event["session"]["revoked"], false);
    assert_eq!(refreshed_event["session"]["device"]["id"], device_id_text);

    let refreshed_history_json = execute_client_operation(
        &app,
        &schema,
        &owner.actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadSessionEventHistory",
        serde_json::json!({
            "input": {
                "afterSequence": refreshed_sequence.saturating_sub(1),
                "limit": 4,
                "filter": {
                    "sessionId": session_id_text.clone()
                }
            }
        }),
    )
    .await?;
    let refreshed_history = refreshed_history_json["sessionEventHistory"]
        .as_array()
        .context("refreshed session event history")?;
    assert_eq!(refreshed_history.len(), 1);
    assert_eq!(refreshed_history[0]["sequence"], refreshed_sequence);
    assert_eq!(refreshed_history[0]["eventKind"], "REFRESHED");
    assert_eq!(refreshed_history[0]["sessionId"], session_id_text);
    assert_eq!(refreshed_history[0]["session"]["revoked"], false);

    let current_session_event_response =
        tokio::time::timeout(Duration::from_secs(2), current_session_event_next)
            .await??
            .context("current session refreshed event response")?;
    assert!(
        current_session_event_response.errors.is_empty(),
        "{:?}",
        current_session_event_response.errors
    );
    let current_session_event_json = current_session_event_response.data.into_json()?;
    let current_session_event = &current_session_event_json["sessionEvents"];
    assert_eq!(current_session_event["eventKind"], "REFRESHED");
    assert_eq!(current_session_event["sessionId"], session_id_text);
    assert_eq!(current_session_event["session"]["id"], session_id_text);
    assert_eq!(
        current_session_event["session"]["device"]["id"],
        device_id_text
    );

    let raw_event_response = tokio::time::timeout(Duration::from_secs(2), raw_event_next)
        .await??
        .context("raw session refreshed event response")?;
    assert!(raw_event_response.errors.is_empty());
    let raw_event_json = raw_event_response.data.into_json()?;
    assert_eq!(raw_event_json["events"]["topic"], SESSION_REFRESHED_TOPIC);
    let payload: SessionRefreshed = serde_json::from_str(
        raw_event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(payload.session.id, owner.session_id);

    let mut revoked_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, owner.actor.clone(), SESSION_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "sessionId": session_id_text.clone() }
            })),
        ),
    ));
    let revoked_event_next = tokio::spawn(async move { revoked_event_stream.next().await });
    tokio::task::yield_now().await;

    let sign_out_response = schema
        .execute(
            graphql_request(&app, owner.actor.clone(), SIGN_OUT_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "sessionId": session_id_text.clone()
                })),
            ),
        )
        .await;
    assert!(
        sign_out_response.errors.is_empty(),
        "{:?}",
        sign_out_response.errors
    );
    let sign_out_json = sign_out_response.data.into_json()?;
    assert_eq!(sign_out_json["signOut"], true);

    let revoked_event_response = tokio::time::timeout(Duration::from_secs(2), revoked_event_next)
        .await??
        .context("typed session revoked event response")?;
    assert!(revoked_event_response.errors.is_empty());
    let revoked_event_json = revoked_event_response.data.into_json()?;
    let revoked_event = &revoked_event_json["sessionEvents"];
    let revoked_sequence = revoked_event["sequence"]
        .as_u64()
        .context("revoked session event sequence")?;
    assert_eq!(revoked_event["eventKind"], "REVOKED");
    assert_eq!(revoked_event["userId"], owner.user_id);
    assert_eq!(revoked_event["sessionId"], session_id_text);
    assert_eq!(revoked_event["session"]["id"], session_id_text);
    assert_eq!(revoked_event["session"]["revoked"], true);
    assert_eq!(revoked_event["session"]["device"]["id"], device_id_text);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(SESSION_REVOKED_TOPIC)
    );

    let revoked_history_json = execute_client_operation(
        &app,
        &schema,
        &owner.actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadSessionEventHistory",
        serde_json::json!({
            "input": {
                "afterSequence": revoked_sequence.saturating_sub(1),
                "limit": 4,
                "filter": {
                    "sessionId": session_id_text.clone()
                }
            }
        }),
    )
    .await?;
    let revoked_history = revoked_history_json["sessionEventHistory"]
        .as_array()
        .context("revoked session event history")?;
    assert_eq!(revoked_history.len(), 1);
    assert_eq!(revoked_history[0]["sequence"], revoked_sequence);
    assert_eq!(revoked_history[0]["eventKind"], "REVOKED");
    assert_eq!(revoked_history[0]["sessionId"], session_id_text);
    assert_eq!(revoked_history[0]["session"]["revoked"], true);
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
