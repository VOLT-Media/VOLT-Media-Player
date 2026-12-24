#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::operations::graphql::{
    LOAD_HARDWARE_ACCELERATION_STATUS_QUERY, OPERATIONS_EVENTS_SUBSCRIPTION,
    REVALIDATE_HARDWARE_ACCELERATION_MUTATION, SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
};
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::audit::model::{AuditLogFilter, AuditLogPage};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.media_ffmpeg_path = Some(root.join("missing-ffmpeg"));
    config.media_ffprobe_path = Some(root.join("missing-ffprobe"));
    config.media_tools_path_fallback_enabled = false;
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn encoding_preferences_are_validated_protected_and_preserved_for_older_clients() -> Result<()> {
    let root = tempdir()?;
    let (app, schema) = test_schema_with_config(test_config(root.path()))?;
    let mutation = "mutation($input: SetHardwareAccelerationPolicyInputType!) { setHardwareAccelerationPolicy(input: $input) { policyMode encodingProfile } }";
    let input = |profile: &str| async_graphql::Variables::from_json(serde_json::json!({"input":{"policyMode":"SOFTWARE_ONLY","encodingProfile":profile}}));
    let anonymous = schema.execute(Request::new(mutation).variables(input("QUALITY"))).await;
    assert!(!anonymous.errors.is_empty());
    for profile in ["PERFORMANCE", "QUALITY", "NORMAL", "QUALITY"] {
        let result = schema.execute(request_with_actor(&app, mutation).variables(input(profile))).await;
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.data.into_json()?["setHardwareAccelerationPolicy"]["encodingProfile"], profile);
    }
    let invalid = schema.execute(request_with_actor(&app, mutation).variables(input("FASTEST"))).await;
    assert!(!invalid.errors.is_empty());
    let old_client = schema.execute(request_with_actor(&app, mutation).variables(async_graphql::Variables::from_json(serde_json::json!({"input":{"policyMode":"AUTOMATIC"}})))).await;
    assert!(old_client.errors.is_empty());
    assert_eq!(old_client.data.into_json()?["setHardwareAccelerationPolicy"]["encodingProfile"], "QUALITY");
    let query = schema.execute(request_with_actor(&app, "{ hardwareAccelerationStatus { encodingProfile } }")).await;
    assert!(query.errors.is_empty());
    assert_eq!(query.data.into_json()?["hardwareAccelerationStatus"]["encodingProfile"], "QUALITY");
    assert!(audit_action_exists(&app, "set_hardware_acceleration_policy")?);
    Ok(())
}

fn test_schema_with_config(config: AppConfig) -> Result<(Arc<App>, volt_server_api::VoltSchema)> {
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    Ok((app, schema))
}

fn request_with_actor(app: &Arc<App>, query: &str) -> Request {
    Request::new(query)
        .data(RequestActor {
            actor: app.system_actor(),
        })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

fn audit_action_exists(app: &App, action: &str) -> Result<bool> {
    let (entries, _) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage {
            limit: 500,
            offset: 0,
        },
    )?;
    Ok(entries.iter().any(|entry| entry.action == action))
}

#[tokio::test(flavor = "multi_thread")]
async fn hardware_acceleration_status_requires_operations_read() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        hardware_acceleration_status_requires_operations_read_case(config, expected_engine).await
    })
    .await
}

async fn hardware_acceleration_status_requires_operations_read_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);

    let anonymous = schema
        .execute(Request::new(
            r#"
            query {
              hardwareAccelerationStatus {
                policyMode
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());

    let response = schema
        .execute(request_with_actor(
            &app,
            LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(
        json["hardwareAccelerationStatus"]["policyMode"],
        "AUTOMATIC"
    );
    assert_eq!(
        json["hardwareAccelerationStatus"]["decodePolicy"]["hardwareDecodingCodecs"],
        serde_json::json!(["h264", "hevc", "vc1"])
    );
    assert!(json["hardwareAccelerationStatus"]["recommendation"]["selectionReason"].is_string());
    assert!(json["hardwareAccelerationStatus"]["stacks"].is_array());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn hardware_acceleration_mutations_are_audited() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        hardware_acceleration_mutations_are_audited_case(config, expected_engine).await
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
            "skipping PostgreSQL hardware acceleration API smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_hardware_accel_{}", uuid::Uuid::now_v7().simple());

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

async fn hardware_acceleration_mutations_are_audited_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);

    let anonymous = schema
        .execute(
            Request::new(SET_HARDWARE_ACCELERATION_POLICY_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "policyMode": "SOFTWARE_ONLY"
                    }
                })),
            ),
        )
        .await;
    assert!(!anonymous.errors.is_empty());

    let policy_response = schema
        .execute(
            request_with_actor(&app, SET_HARDWARE_ACCELERATION_POLICY_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "policyMode": "SOFTWARE_ONLY",
                        "decodePolicy": {
                            "hardwareDecodingCodecs": ["h264", "hevc", "vp9"],
                            "enableDecodingColorDepth10Hevc": false,
                            "enableDecodingColorDepth10Vp9": false,
                            "enableDecodingColorDepth10HevcRext": true,
                            "enableDecodingColorDepth12HevcRext": true
                        }
                    }
                })),
            ),
        )
        .await;

    assert!(policy_response.errors.is_empty());
    let policy_json = policy_response.data.into_json()?;
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["policyMode"],
        "SOFTWARE_ONLY"
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["recommendation"]["selectionReason"],
        "POLICY_SOFTWARE_ONLY"
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["decodePolicy"]["hardwareDecodingCodecs"],
        serde_json::json!(["h264", "hevc", "vp9"])
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["decodePolicy"]["enableDecodingColorDepth10Hevc"],
        false
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["decodePolicy"]["enableDecodingColorDepth10Vp9"],
        false
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["decodePolicy"]["enableDecodingColorDepth10HevcRext"],
        true
    );
    assert_eq!(
        policy_json["setHardwareAccelerationPolicy"]["decodePolicy"]["enableDecodingColorDepth12HevcRext"],
        true
    );

    let revalidate_response = schema
        .execute(request_with_actor(
            &app,
            REVALIDATE_HARDWARE_ACCELERATION_MUTATION,
        ))
        .await;

    assert!(revalidate_response.errors.is_empty());
    let revalidate_json = revalidate_response.data.into_json()?;
    assert_eq!(
        revalidate_json["revalidateHardwareAcceleration"]["validationInProgress"],
        true
    );

    assert!(audit_action_exists(
        &app,
        "set_hardware_acceleration_policy"
    )?);
    assert!(audit_action_exists(
        &app,
        "revalidate_hardware_acceleration"
    )?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_events_subscription_receives_hardware_acceleration_policy_changes() -> Result<()>
{
    run_datastore_case(|config, expected_engine| async move {
        operations_events_subscription_receives_hardware_acceleration_policy_changes_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn operations_events_subscription_receives_hardware_acceleration_policy_changes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);

    let mut stream = Box::pin(schema.clone().execute_stream(
        request_with_actor(&app, OPERATIONS_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "eventKinds": ["HARDWARE_ACCELERATION_POLICY_CHANGED"]
                }
            })),
        ),
    ));
    let next_event = listen(async move { stream.next().await }).await;

    let policy_response = schema
        .execute(
            request_with_actor(&app, SET_HARDWARE_ACCELERATION_POLICY_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "policyMode": "SOFTWARE_ONLY",
                        "decodePolicy": {
                            "hardwareDecodingCodecs": ["h264", "hevc"],
                            "enableDecodingColorDepth10Hevc": false,
                            "enableDecodingColorDepth10Vp9": false,
                            "enableDecodingColorDepth10HevcRext": false,
                            "enableDecodingColorDepth12HevcRext": false
                        }
                    }
                })),
            ),
        )
        .await;
    assert!(
        policy_response.errors.is_empty(),
        "{:?}",
        policy_response.errors
    );

    let event_response = tokio::time::timeout(Duration::from_secs(2), next_event)
        .await??
        .context("operations event")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["operationsEvents"]["eventKind"],
        "HARDWARE_ACCELERATION_POLICY_CHANGED"
    );
    assert_eq!(
        event_json["operationsEvents"]["hardwareAccelerationStatus"]["policyMode"],
        "SOFTWARE_ONLY"
    );
    assert_eq!(
        event_json["operationsEvents"]["hardwareAccelerationStatus"]["decodePolicy"]["hardwareDecodingCodecs"],
        serde_json::json!(["h264", "hevc"])
    );
    assert_eq!(
        event_json["operationsEvents"]["hardwareAccelerationStatus"]["recommendation"]["selectionReason"],
        "POLICY_SOFTWARE_ONLY"
    );
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
