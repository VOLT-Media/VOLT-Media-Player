use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::devices::graphql::{
    DEVICE_EVENTS_SUBSCRIPTION, LOAD_CURRENT_DEVICE_QUERY, LOAD_DEVICE_QUERY, LOAD_DEVICES_QUERY,
};
use volt_model::devices::events::{
    DEVICE_CAPABILITIES_UPDATED_TOPIC, DEVICE_CUSTOM_NAME_UPDATED_TOPIC, DEVICE_DELETED_TOPIC,
    DEVICE_RENAMED_TOPIC, DeviceRenamed,
};
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const NATIVE_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/native/volt-client-native/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/devices/graphql.rs")
);
const WASM_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/wasm/volt-client-wasm/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/devices/graphql.rs")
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
            "{source_label} client device operation {operation_name} failed: {:?}",
            response.errors
        );
    }
    response
        .data
        .into_json()
        .with_context(|| format!("serialize {source_label} {operation_name} response"))
}

async fn assert_device_client_queries_execute(
    app: &Arc<App>,
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    device_id: &str,
) -> Result<()> {
    for (source_label, source) in [
        ("native", NATIVE_CLIENT_SOURCE),
        ("wasm", WASM_CLIENT_SOURCE),
    ] {
        let current_json = execute_client_operation(
            app,
            schema,
            actor,
            source_label,
            source,
            "LoadCurrentDevice",
            serde_json::json!({}),
        )
        .await?;
        assert_eq!(current_json["currentDevice"]["id"], device_id);
        assert_eq!(current_json["currentDevice"]["name"], "Owner Web");

        let devices_json = execute_client_operation(
            app,
            schema,
            actor,
            source_label,
            source,
            "LoadDevices",
            serde_json::json!({}),
        )
        .await?;
        assert_eq!(devices_json["currentDevice"]["id"], device_id);
        let device = devices_json["devices"]
            .as_array()
            .and_then(|devices| devices.iter().find(|device| device["id"] == device_id))
            .with_context(|| format!("{source_label} device list contains current device"))?;
        assert_eq!(device["sessions"][0]["deviceId"], device_id);
    }
    Ok(())
}

fn owner_actor(app: &Arc<App>) -> Result<ActorContext> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    sign_in_device(app, "devices-graphql", "Owner Web", "web")
}

fn sign_in_device(
    app: &Arc<App>,
    client_device_id: &str,
    name: &str,
    platform: &str,
) -> Result<ActorContext> {
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: name.to_string(),
            platform: platform.to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&auth.access_token, false)
}

#[tokio::test]
async fn device_graphql_actions_emit_events_and_project_state() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        device_graphql_actions_emit_events_and_project_state_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL devices GraphQL smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_devices_graphql_{}", uuid::Uuid::now_v7().simple());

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

async fn device_graphql_actions_emit_events_and_project_state_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = owner_actor(&app)?;
    let device_id = actor.device_id().context("owner device id")?;
    let device_id_text = device_id.to_string();

    let query_response = schema
        .execute(
            graphql_request(&app, actor.clone(), LOAD_DEVICE_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "deviceId": device_id_text.clone()
                })),
            ),
        )
        .await;
    assert!(
        query_response.errors.is_empty(),
        "{:?}",
        query_response.errors
    );
    let query_json = query_response.data.into_json()?;
    assert_eq!(query_json["device"]["id"], device_id_text);
    assert_eq!(query_json["device"]["name"], "Owner Web");
    assert!(query_json["device"]["customName"].is_null());
    assert_eq!(query_json["device"]["platform"], "web");
    assert!(query_json["device"]["clientCapabilities"].is_null());
    assert_eq!(
        query_json["device"]["sessions"][0]["deviceId"],
        device_id_text
    );
    assert_eq!(query_json["device"]["sessions"][0]["revoked"], false);

    let current_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            LOAD_CURRENT_DEVICE_QUERY,
        ))
        .await;
    assert!(
        current_response.errors.is_empty(),
        "{:?}",
        current_response.errors
    );
    let current_json = current_response.data.into_json()?;
    assert_eq!(current_json["currentDevice"]["id"], device_id_text);
    assert_eq!(current_json["currentDevice"]["name"], "Owner Web");
    assert!(current_json["currentDevice"]["customName"].is_null());
    assert_eq!(current_json["currentDevice"]["platform"], "web");
    assert!(current_json["currentDevice"]["clientCapabilities"].is_null());
    assert_eq!(
        current_json["currentDevice"]["sessions"][0]["deviceId"],
        device_id_text
    );
    assert_eq!(
        current_json["currentDevice"]["sessions"][0]["revoked"],
        false
    );

    let devices_response = schema
        .execute(graphql_request(&app, actor.clone(), LOAD_DEVICES_QUERY))
        .await;
    assert!(
        devices_response.errors.is_empty(),
        "{:?}",
        devices_response.errors
    );
    let devices_json = devices_response.data.into_json()?;
    assert_eq!(devices_json["currentDevice"]["id"], device_id_text);
    assert_eq!(devices_json["currentDevice"]["name"], "Owner Web");
    assert!(devices_json["currentDevice"]["customName"].is_null());
    assert_eq!(devices_json["currentDevice"]["platform"], "web");
    assert!(devices_json["currentDevice"]["clientCapabilities"].is_null());
    assert_eq!(
        devices_json["currentDevice"]["sessions"][0]["deviceId"],
        device_id_text
    );
    assert_eq!(
        devices_json["currentDevice"]["sessions"][0]["revoked"],
        false
    );
    assert_eq!(devices_json["devices"][0]["id"], device_id_text);
    assert_eq!(devices_json["devices"][0]["name"], "Owner Web");
    assert!(devices_json["devices"][0]["customName"].is_null());
    assert_eq!(devices_json["devices"][0]["platform"], "web");
    assert!(devices_json["devices"][0]["clientCapabilities"].is_null());
    assert_eq!(
        devices_json["devices"][0]["sessions"][0]["deviceId"],
        device_id_text
    );
    assert_eq!(devices_json["devices"][0]["sessions"][0]["revoked"], false);

    assert_device_client_queries_execute(&app, &schema, &actor, &device_id_text).await?;

    let mut raw_event_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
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

    let mut device_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DEVICE_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "deviceId": device_id_text.clone() }
            })),
        ),
    ));
    let device_event_next = tokio::spawn(async move { device_event_stream.next().await });
    tokio::task::yield_now().await;

    let mut current_device_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DEVICE_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "currentDeviceOnly": true }
            })),
        ),
    ));
    let current_device_event_next =
        tokio::spawn(async move { current_device_event_stream.next().await });
    tokio::task::yield_now().await;

    let rename_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "RenameCurrentDevice",
        serde_json::json!({ "name": "Bedroom TV" }),
    )
    .await?;
    assert_eq!(rename_json["renameCurrentDevice"]["id"], device_id_text);
    assert_eq!(rename_json["renameCurrentDevice"]["name"], "Bedroom TV");
    assert!(rename_json["renameCurrentDevice"]["customName"].is_null());

    let device_event_response = tokio::time::timeout(Duration::from_secs(2), device_event_next)
        .await??
        .context("typed device renamed event response")?;
    assert!(device_event_response.errors.is_empty());
    let device_event_json = device_event_response.data.into_json()?;
    let device_event = &device_event_json["deviceEvents"];
    let device_rename_sequence = device_event["sequence"]
        .as_u64()
        .context("device rename sequence")?;
    assert!(device_rename_sequence > 0);
    assert!(device_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(device_event["eventKind"], "RENAMED");
    assert_eq!(device_event["deviceId"], device_id_text);
    assert_eq!(device_event["device"]["id"], device_id_text);
    assert_eq!(device_event["device"]["name"], "Bedroom TV");
    assert!(device_event["device"]["customName"].is_null());
    assert_eq!(
        device_event["device"]["sessions"][0]["deviceId"],
        device_id_text
    );
    assert_eq!(device_event["device"]["sessions"][0]["revoked"], false);

    let device_history_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadDeviceEventHistory",
        serde_json::json!({
            "input": {
                "afterSequence": device_rename_sequence.saturating_sub(1),
                "limit": 4,
                "filter": {
                    "deviceId": device_id_text.clone()
                }
            }
        }),
    )
    .await?;
    let device_history = device_history_json["deviceEventHistory"]
        .as_array()
        .context("device event history")?;
    assert_eq!(device_history.len(), 1);
    assert_eq!(device_history[0]["sequence"], device_rename_sequence);
    assert_eq!(device_history[0]["eventKind"], "RENAMED");
    assert_eq!(device_history[0]["deviceId"], device_id_text);
    assert_eq!(device_history[0]["device"]["name"], "Bedroom TV");

    let current_device_event_response =
        tokio::time::timeout(Duration::from_secs(2), current_device_event_next)
            .await??
            .context("current device renamed event response")?;
    assert!(
        current_device_event_response.errors.is_empty(),
        "{:?}",
        current_device_event_response.errors
    );
    let current_device_event_json = current_device_event_response.data.into_json()?;
    let current_device_event = &current_device_event_json["deviceEvents"];
    assert_eq!(current_device_event["eventKind"], "RENAMED");
    assert_eq!(current_device_event["deviceId"], device_id_text);
    assert_eq!(current_device_event["device"]["id"], device_id_text);
    assert_eq!(current_device_event["device"]["name"], "Bedroom TV");

    let raw_event_response = tokio::time::timeout(Duration::from_secs(2), raw_event_next)
        .await??
        .context("raw device renamed event response")?;
    assert!(raw_event_response.errors.is_empty());
    let raw_event_json = raw_event_response.data.into_json()?;
    assert_eq!(raw_event_json["events"]["topic"], DEVICE_RENAMED_TOPIC);
    let payload: DeviceRenamed = serde_json::from_str(
        raw_event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(payload.device_id, device_id);
    assert_eq!(payload.name, "Bedroom TV");
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(DEVICE_RENAMED_TOPIC)
    );

    let mut custom_name_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DEVICE_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "deviceId": device_id_text.clone() }
            })),
        ),
    ));
    let custom_name_event_next = tokio::spawn(async move { custom_name_event_stream.next().await });
    tokio::task::yield_now().await;

    let custom_name_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "SetDeviceCustomName",
        serde_json::json!({
            "input": {
                "deviceId": device_id_text.clone(),
                "customName": "Bedroom",
            }
        }),
    )
    .await?;
    assert_eq!(
        custom_name_json["setDeviceCustomName"]["id"],
        device_id_text
    );
    assert_eq!(
        custom_name_json["setDeviceCustomName"]["customName"],
        "Bedroom"
    );

    let custom_name_event_response =
        tokio::time::timeout(Duration::from_secs(2), custom_name_event_next)
            .await??
            .context("typed device custom name event response")?;
    assert!(
        custom_name_event_response.errors.is_empty(),
        "{:?}",
        custom_name_event_response.errors
    );
    let custom_name_event_json = custom_name_event_response.data.into_json()?;
    let custom_name_event = &custom_name_event_json["deviceEvents"];
    assert_eq!(custom_name_event["eventKind"], "CUSTOM_NAME_UPDATED");
    assert_eq!(custom_name_event["deviceId"], device_id_text);
    assert_eq!(custom_name_event["device"]["id"], device_id_text);
    assert_eq!(custom_name_event["device"]["customName"], "Bedroom");
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(DEVICE_CUSTOM_NAME_UPDATED_TOPIC)
    );

    let mut capabilities_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DEVICE_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "deviceId": device_id_text.clone() }
            })),
        ),
    ));
    let capabilities_event_next =
        tokio::spawn(async move { capabilities_event_stream.next().await });
    tokio::task::yield_now().await;

    let capabilities_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "UpdateDeviceCapabilities",
        serde_json::json!({
            "input": {
                "deviceId": device_id_text.clone(),
                "capabilities": {
                    "playableMediaTypes": ["Video"],
                    "supportedCommands": ["play", "pause"],
                    "supportsMediaControl": true,
                    "supportsPersistentIdentifier": true,
                    "appStoreUrl": "https://example.test/app",
                    "iconUrl": "https://example.test/icon.png",
                }
            }
        }),
    )
    .await?;
    let updated_device = &capabilities_json["updateDeviceCapabilities"];
    assert_eq!(updated_device["id"], device_id_text);
    assert_eq!(updated_device["capabilities"][0], "BROWSER_PLAYBACK");
    assert_eq!(
        updated_device["clientCapabilities"]["playableMediaTypes"][0],
        "Video"
    );
    assert_eq!(
        updated_device["clientCapabilities"]["supportedCommands"][0],
        "play"
    );
    assert_eq!(
        updated_device["clientCapabilities"]["supportsMediaControl"],
        true
    );
    assert_eq!(
        updated_device["clientCapabilities"]["supportsPersistentIdentifier"],
        true
    );
    assert_eq!(
        updated_device["clientCapabilities"]["appStoreUrl"],
        "https://example.test/app"
    );
    assert_eq!(
        updated_device["clientCapabilities"]["iconUrl"],
        "https://example.test/icon.png"
    );

    let capabilities_event_response =
        tokio::time::timeout(Duration::from_secs(2), capabilities_event_next)
            .await??
            .context("typed device capabilities event response")?;
    assert!(
        capabilities_event_response.errors.is_empty(),
        "{:?}",
        capabilities_event_response.errors
    );
    let capabilities_event_json = capabilities_event_response.data.into_json()?;
    let capabilities_event = &capabilities_event_json["deviceEvents"];
    assert_eq!(capabilities_event["eventKind"], "CAPABILITIES_UPDATED");
    assert_eq!(capabilities_event["deviceId"], device_id_text);
    assert_eq!(
        capabilities_event["device"]["clientCapabilities"]["playableMediaTypes"][0],
        "Video"
    );
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(DEVICE_CAPABILITIES_UPDATED_TOPIC)
    );

    let removable_actor =
        sign_in_device(&app, "devices-removable", "Kitchen Display", "androidtv")?;
    let removable_device_id = removable_actor.device_id().context("removable device id")?;
    let removable_device_id_text = removable_device_id.to_string();
    let mut delete_event_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), DEVICE_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": { "deviceId": removable_device_id_text.clone() }
            })),
        ),
    ));
    let delete_event_next = tokio::spawn(async move { delete_event_stream.next().await });
    tokio::task::yield_now().await;

    let delete_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "DeleteDevice",
        serde_json::json!({
            "input": {
                "deviceId": removable_device_id_text.clone()
            }
        }),
    )
    .await?;
    assert_eq!(
        delete_json["deleteDevice"]["deviceId"],
        removable_device_id_text
    );

    let delete_event_response = tokio::time::timeout(Duration::from_secs(2), delete_event_next)
        .await??
        .context("typed device deleted event response")?;
    assert!(
        delete_event_response.errors.is_empty(),
        "{:?}",
        delete_event_response.errors
    );
    let delete_event_json = delete_event_response.data.into_json()?;
    let delete_event = &delete_event_json["deviceEvents"];
    let device_delete_sequence = delete_event["sequence"]
        .as_u64()
        .context("device delete sequence")?;
    assert_eq!(delete_event["eventKind"], "DELETED");
    assert_eq!(delete_event["deviceId"], removable_device_id_text);
    assert!(delete_event["device"].is_null());
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(DEVICE_DELETED_TOPIC)
    );

    let deleted_device_history_json = execute_client_operation(
        &app,
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadDeviceEventHistory",
        serde_json::json!({
            "input": {
                "afterSequence": device_delete_sequence.saturating_sub(1),
                "limit": 4,
                "filter": {
                    "deviceId": removable_device_id_text.clone()
                }
            }
        }),
    )
    .await?;
    let deleted_device_history = deleted_device_history_json["deviceEventHistory"]
        .as_array()
        .context("deleted device event history")?;
    assert_eq!(deleted_device_history.len(), 1);
    assert_eq!(
        deleted_device_history[0]["sequence"],
        device_delete_sequence
    );
    assert_eq!(deleted_device_history[0]["eventKind"], "DELETED");
    assert_eq!(
        deleted_device_history[0]["deviceId"],
        removable_device_id_text
    );
    assert!(deleted_device_history[0]["device"].is_null());

    let final_query_response = schema
        .execute(graphql_request(&app, actor, LOAD_DEVICES_QUERY))
        .await;
    assert!(
        final_query_response.errors.is_empty(),
        "{:?}",
        final_query_response.errors
    );
    let final_query_json = final_query_response.data.into_json()?;
    let final_devices = final_query_json["devices"]
        .as_array()
        .context("final devices array")?;
    assert!(
        final_devices
            .iter()
            .all(|device| device["id"] != removable_device_id_text)
    );
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
