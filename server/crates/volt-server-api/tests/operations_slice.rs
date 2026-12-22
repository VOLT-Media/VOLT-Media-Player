#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::audit::graphql::LOAD_AUDIT_LOG_QUERY;
use volt_client_core::operations::graphql::{
    LOAD_EVENT_LOG_STATS_QUERY, LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
    LOAD_MEDIA_RUNTIME_STATUS_QUERY, LOAD_OPERATIONS_DASHBOARD_QUERY, LOAD_REQUEST_HISTORY_QUERY,
    LOAD_RESOURCE_HISTORY_QUERY, OPERATIONS_EVENT_HISTORY_QUERY, OPERATIONS_EVENTS_SUBSCRIPTION,
    SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
};
use volt_model::media_runtime::HardwareAccelerationPolicyMode;
use volt_model::operations::{
    HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC, HardwareAccelerationPolicyChanged,
};
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_api::{build_router, build_schema};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::operations::model::{HostSample, OperationsHistoryInput};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.metrics_export_enabled = true;
    config.metrics_export_bearer_token = Some("metrics-secret".to_string());
    config.metrics_sampling_interval_secs = 1;
    config.metrics_flush_interval_secs = 1;
    config
}

async fn execute_client_operation(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    operation: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    let response = schema
        .execute(
            GraphqlRequest::new(operation)
                .variables(async_graphql::Variables::from_json(variables))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "shared client operations query {operation_name} failed: {:?}",
            response.errors
        );
    }
    response
        .data
        .into_json()
        .with_context(|| format!("serialize shared client {operation_name} response"))
}

async fn assert_operations_client_queries_execute(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
) -> Result<()> {
    let dashboard_json = execute_client_operation(
        schema,
        actor,
        LOAD_OPERATIONS_DASHBOARD_QUERY,
        "LoadOperationsDashboard",
        serde_json::json!({}),
    )
    .await?;
    assert_eq!(
        dashboard_json["operationsDashboard"]["resources"]["cpuPercent"],
        18.0
    );

    let event_log_stats_json = execute_client_operation(
        schema,
        actor,
        LOAD_EVENT_LOG_STATS_QUERY,
        "LoadEventLogStats",
        serde_json::json!({}),
    )
    .await?;
    assert!(event_log_stats_json["eventLogStats"]["retainedEventCount"].is_number());
    assert!(event_log_stats_json["eventLogStats"]["nextLiveSequence"].is_number());

    let history_variables = serde_json::json!({
        "input": {
            "startMs": 0,
            "endMs": 60_000,
        }
    });
    let resource_history_json = execute_client_operation(
        schema,
        actor,
        LOAD_RESOURCE_HISTORY_QUERY,
        "LoadResourceHistory",
        history_variables.clone(),
    )
    .await?;
    assert!(resource_history_json["resourceHistory"]["resolution"].is_string());
    assert_eq!(
        resource_history_json["resourceHistory"]["points"][0]["occurredAtMs"],
        0
    );

    let request_history_json = execute_client_operation(
        schema,
        actor,
        LOAD_REQUEST_HISTORY_QUERY,
        "LoadRequestHistory",
        history_variables,
    )
    .await?;
    assert!(request_history_json["requestHistory"]["resolution"].is_string());

    let runtime_status_json = execute_client_operation(
        schema,
        actor,
        LOAD_MEDIA_RUNTIME_STATUS_QUERY,
        "LoadMediaRuntimeStatus",
        serde_json::json!({}),
    )
    .await?;
    assert!(runtime_status_json["mediaRuntimeStatus"]["probe"]["backendKind"].is_string());

    let hardware_status_json = execute_client_operation(
        schema,
        actor,
        LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
        "LoadHardwareAccelerationStatus",
        serde_json::json!({}),
    )
    .await?;
    assert!(hardware_status_json["hardwareAccelerationStatus"]["policyMode"].is_string());

    let audit_log_json = execute_client_operation(
        schema,
        actor,
        LOAD_AUDIT_LOG_QUERY,
        "LoadAuditLog",
        serde_json::json!({ "filter": null, "page": { "limit": 10, "offset": 0 } }),
    )
    .await?;
    assert!(audit_log_json["auditLog"]["totalCount"].is_number());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_graphql_queries_require_operations_read() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        operations_graphql_queries_require_operations_read_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL operations smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_operations_{}", uuid::Uuid::now_v7().simple());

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

async fn operations_graphql_queries_require_operations_read_case(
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
              operationsDashboard {
                generatedAtMs
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());

    app.operations_service().record_host_sample(HostSample {
        observed_at_ms: 10_000,
        volt_cpu_percent: Some(2.5),
        volt_memory_used_bytes: Some(25),
        cpu_percent: 18.0,
        memory_used_bytes: 100,
        memory_total_bytes: 200,
        disk_used_bytes: 300,
        disk_total_bytes: 400,
        network_rx_bytes: 1000,
        network_tx_bytes: 1500,
        database_ok: true,
    });
    app.operations_service().flush_dirty_buckets()?;

    let actor = app.system_actor();
    let response = schema
        .execute(
            GraphqlRequest::new(
                r#"
                query {
                  operationsDashboard {
                    resources {
                      cpuPercent
                      voltCpuPercent
                      voltMemoryUsedBytes
                    }
                    health {
                      databaseOk
                    }
                  }
                  mediaRuntimeStatus {
                    state
                    probe {
                      backendKind
                    }
                    streamWorker {
                      capabilities {
                        canHlsTranscode
                      }
                    }
                  }
                  resourceHistory(input: { startMs: 0, endMs: 60000 }) {
                    resolution
                    points {
                      occurredAtMs
                      voltCpuPercent
                      voltMemoryUsedBytes
                    }
                  }
                  eventLogStats {
                    retainedEventCount
                    nextLiveSequence
                  }
                  metadataProviderStatus {
                    provider
                    state
                    healthy
                    baseUrlConfigured
                    registrationSecretEmbedded
                    enrolled
                    message
                  }
                }
            "#,
            )
            .data(RequestActor {
                actor: actor.clone(),
            }),
        )
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["operationsDashboard"]["resources"]["cpuPercent"], 18.0);
    assert_eq!(json["operationsDashboard"]["resources"]["voltCpuPercent"], 2.5);
    assert_eq!(json["operationsDashboard"]["resources"]["voltMemoryUsedBytes"], 25);
    assert_eq!(json["resourceHistory"]["points"][0]["voltCpuPercent"], 2.5);
    assert_eq!(json["resourceHistory"]["points"][0]["voltMemoryUsedBytes"], 25);
    assert!(json["mediaRuntimeStatus"]["probe"]["backendKind"].is_string());
    assert_eq!(json["resourceHistory"]["points"][0]["occurredAtMs"], 0);
    assert!(json["eventLogStats"]["retainedEventCount"].is_number());
    let provider = &json["metadataProviderStatus"];
    assert_eq!(provider["provider"], "smg");
    assert!(provider["state"].is_string());
    assert!(provider["healthy"].is_boolean());
    assert!(provider["registrationSecretEmbedded"].is_boolean());
    assert!(!provider["message"].as_str().unwrap_or_default().is_empty());
    if provider["baseUrlConfigured"] == false {
        assert_eq!(provider["state"], "unconfigured");
        assert_eq!(provider["healthy"], false);
    }
    assert!(
        json["eventLogStats"]["nextLiveSequence"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );

    assert_operations_client_queries_execute(&schema, &actor).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn operations_events_subscription_receives_hardware_policy_changes() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        operations_events_subscription_receives_hardware_policy_changes_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn operations_events_subscription_receives_hardware_policy_changes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = app.system_actor();

    let mut stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(OPERATIONS_EVENTS_SUBSCRIPTION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "filter": {
                        "eventKinds": ["HARDWARE_ACCELERATION_POLICY_CHANGED"]
                    }
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        ),
    );
    let next_response = listen(async move { stream.next().await }).await;

    let mutation = schema
        .execute(
            GraphqlRequest::new(SET_HARDWARE_ACCELERATION_POLICY_MUTATION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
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
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                })
                .data(RequestAction {
                    action: app.graphql_action_context(false),
                }),
        )
        .await;
    assert!(mutation.errors.is_empty(), "{:?}", mutation.errors);
    let mutation_json = mutation.data.into_json()?;
    assert_eq!(
        mutation_json["setHardwareAccelerationPolicy"]["policyMode"],
        "SOFTWARE_ONLY"
    );

    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .context("operations hardware policy event response")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["operationsEvents"];
    assert!(event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(event["eventKind"], "HARDWARE_ACCELERATION_POLICY_CHANGED");
    assert_eq!(
        event["hardwareAccelerationStatus"]["policyMode"],
        "SOFTWARE_ONLY"
    );
    assert_eq!(
        event["hardwareAccelerationStatus"]["decodePolicy"]["hardwareDecodingCodecs"],
        serde_json::json!(["h264", "hevc", "vp9"])
    );
    assert_eq!(
        event["hardwareAccelerationStatus"]["recommendation"]["selectionReason"],
        "POLICY_SOFTWARE_ONLY"
    );
    let event_sequence = event["sequence"].clone();

    let history_response = schema
        .execute(
            GraphqlRequest::new(OPERATIONS_EVENT_HISTORY_QUERY)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 10,
                        "filter": {
                            "eventKinds": ["HARDWARE_ACCELERATION_POLICY_CHANGED"]
                        }
                    }
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        )
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_events = history_json["operationsEventHistory"]
        .as_array()
        .context("operations event history")?;
    let history_event = history_events
        .iter()
        .find(|event| event["sequence"] == event_sequence)
        .context("replayed operations event")?;
    assert_eq!(
        history_event["eventKind"],
        "HARDWARE_ACCELERATION_POLICY_CHANGED"
    );
    assert_eq!(history_event["sequence"], event["sequence"]);
    assert_eq!(
        history_event["hardwareAccelerationStatus"]["policyMode"],
        "SOFTWARE_ONLY"
    );

    let event_log_entry = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 100)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC)
        .context("hardware acceleration policy changed event log entry")?;
    let policy_changed: HardwareAccelerationPolicyChanged =
        serde_json::from_value(event_log_entry.payload)?;
    assert_eq!(
        policy_changed.status.policy_mode,
        HardwareAccelerationPolicyMode::SoftwareOnly
    );
    let hardware_decoding_codecs = policy_changed
        .status
        .decode_policy
        .hardware_decoding_codecs
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    assert_eq!(hardware_decoding_codecs, ["h264", "hevc", "vp9"]);
    assert!(
        !policy_changed
            .status
            .decode_policy
            .enable_decoding_color_depth_10_hevc
    );
    assert!(
        !policy_changed
            .status
            .decode_policy
            .enable_decoding_color_depth_10_vp9
    );
    assert!(
        policy_changed
            .status
            .decode_policy
            .enable_decoding_color_depth_10_hevc_rext
    );
    assert!(
        policy_changed
            .status
            .decode_policy
            .enable_decoding_color_depth_12_hevc_rext
    );

    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn http_routes_record_control_plane_metrics() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        http_routes_record_control_plane_metrics_case(config, expected_engine).await
    })
    .await
}

async fn http_routes_record_control_plane_metrics_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4100,
    ))));

    let response = router
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok()),
        Some("/player/")
    );

    let response = router
        .clone()
        .oneshot(Request::builder().uri("/health").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/graphql")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"query":"query { __typename }"}"#))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);

    app.operations_service().flush_dirty_buckets()?;
    let now_ms = volt_model::common::time::TimestampMs::now().0;
    let history = app.request_history(
        &app.system_actor(),
        OperationsHistoryInput {
            start_ms: Some(now_ms.saturating_sub(60_000)),
            end_ms: Some(now_ms + 60_000),
        },
    )?;

    assert_eq!(history.points.len(), 1);
    assert_eq!(history.points[0].request_count, 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn metrics_endpoint_enforces_enablement_and_remote_token_auth() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        metrics_endpoint_enforces_enablement_and_remote_token_auth_case(config, expected_engine)
            .await
    })
    .await
}

async fn metrics_endpoint_enforces_enablement_and_remote_token_auth_case(
    mut config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    config.metrics_export_enabled = false;
    let mut enabled_config = config.clone();
    enabled_config.metrics_export_enabled = true;

    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let disabled_router = build_router(app.clone()).layer(MockConnectInfo(
        std::net::SocketAddr::from(([127, 0, 0, 1], 4200)),
    ));

    let response = disabled_router
        .clone()
        .oneshot(Request::builder().uri("/metrics").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let enabled_app = Arc::new(App::new(enabled_config)?);
    assert_eq!(enabled_app.datastore().engine(), expected_engine);
    enabled_app
        .operations_service()
        .record_host_sample(HostSample {
            observed_at_ms: 20_000,
            volt_cpu_percent: Some(2.5),
            volt_memory_used_bytes: Some(25),
            cpu_percent: 25.0,
            memory_used_bytes: 1024,
            memory_total_bytes: 2048,
            disk_used_bytes: 4096,
            disk_total_bytes: 8192,
            network_rx_bytes: 5000,
            network_tx_bytes: 7000,
            database_ok: true,
        });

    let loopback_router = build_router(enabled_app.clone()).layer(MockConnectInfo(
        std::net::SocketAddr::from(([127, 0, 0, 1], 4300)),
    ));
    let loopback_response = loopback_router
        .clone()
        .oneshot(Request::builder().uri("/metrics").body(Body::empty())?)
        .await?;
    assert_eq!(loopback_response.status(), StatusCode::OK);
    let loopback_body = to_bytes(loopback_response.into_body(), usize::MAX).await?;
    let loopback_text = String::from_utf8(loopback_body.to_vec())?;
    assert!(loopback_text.contains("volt_host_cpu_percent"));

    let remote_router = build_router(enabled_app).layer(MockConnectInfo(
        std::net::SocketAddr::from(([203, 0, 113, 42], 4400)),
    ));
    let unauthorized = remote_router
        .clone()
        .oneshot(Request::builder().uri("/metrics").body(Body::empty())?)
        .await?;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

    let authorized = remote_router
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .header("authorization", "Bearer metrics-secret")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(authorized.status(), StatusCode::OK);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn root_should_serve_built_web_assets_with_spa_fallback() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        root_should_serve_built_web_assets_with_spa_fallback_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn root_should_serve_built_web_assets_with_spa_fallback_case(
    mut config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let web_dir = root.join("web");
    std::fs::create_dir_all(web_dir.join("player").join("assets"))?;
    std::fs::create_dir_all(web_dir.join("admin").join("assets"))?;
    std::fs::write(
        web_dir.join("player").join("index.html"),
        "<!doctype html><html><body>Volt Player Shell</body></html>",
    )?;
    std::fs::write(
        web_dir.join("admin").join("index.html"),
        "<!doctype html><html><body>Volt Admin Shell</body></html>",
    )?;
    std::fs::write(
        web_dir.join("player").join("assets/app.js"),
        "console.log('volt-player');",
    )?;
    std::fs::write(
        web_dir.join("admin").join("assets/app.js"),
        "console.log('volt-admin');",
    )?;

    config.web_asset_dir = Some(web_dir);
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let root = router
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty())?)
        .await?;
    assert_eq!(root.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        root.headers()
            .get("location")
            .and_then(|value| value.to_str().ok()),
        Some("/player/")
    );

    let operations = router
        .clone()
        .oneshot(Request::builder().uri("/operations").body(Body::empty())?)
        .await?;
    assert_eq!(operations.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        operations
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok()),
        Some("/admin/operations")
    );

    let player_root = router
        .clone()
        .oneshot(Request::builder().uri("/player/").body(Body::empty())?)
        .await?;
    assert_eq!(player_root.status(), StatusCode::OK);
    let root_body = to_bytes(player_root.into_body(), usize::MAX).await?;
    let root_text = String::from_utf8(root_body.to_vec())?;
    assert!(root_text.contains("Volt Player Shell"));

    let admin_spa_route = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/operations")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(admin_spa_route.status(), StatusCode::OK);
    let admin_body = to_bytes(admin_spa_route.into_body(), usize::MAX).await?;
    let admin_text = String::from_utf8(admin_body.to_vec())?;
    assert!(admin_text.contains("Volt Admin Shell"));

    let spa_route = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/player/movies/arrival")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(spa_route.status(), StatusCode::OK);
    let spa_body = to_bytes(spa_route.into_body(), usize::MAX).await?;
    let spa_text = String::from_utf8(spa_body.to_vec())?;
    assert!(spa_text.contains("Volt Player Shell"));

    let player_asset = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/player/assets/app.js")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(player_asset.status(), StatusCode::OK);
    let player_asset_body = to_bytes(player_asset.into_body(), usize::MAX).await?;
    assert_eq!(
        String::from_utf8(player_asset_body.to_vec())?,
        "console.log('volt-player');"
    );

    let admin_asset = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/assets/app.js")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(admin_asset.status(), StatusCode::OK);
    let admin_asset_body = to_bytes(admin_asset.into_body(), usize::MAX).await?;
    assert_eq!(
        String::from_utf8(admin_asset_body.to_vec())?,
        "console.log('volt-admin');"
    );

    let missing_asset = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/player/assets/missing.js")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);

    let missing_admin_asset = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/assets/missing.js")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_admin_asset.status(), StatusCode::NOT_FOUND);

    let playground = router
        .oneshot(Request::builder().uri("/playground").body(Body::empty())?)
        .await?;
    assert_eq!(playground.status(), StatusCode::OK);
    let playground_body = to_bytes(playground.into_body(), usize::MAX).await?;
    let playground_text = String::from_utf8(playground_body.to_vec())?;
    assert!(playground_text.contains("GraphQL"));
    Ok(())
}

#[tokio::test]
async fn pages_limit_scripts_and_framing_and_the_playground_stays_on_the_server_computer() -> Result<()> {
    let temp = tempdir()?;
    let web = temp.path().join("web");
    std::fs::create_dir_all(web.join("player"))?;
    std::fs::create_dir_all(web.join("admin"))?;
    let page = "<!doctype html><script type=\"module\" src=\"/player/app.js\"></script>";
    std::fs::write(web.join("player/index.html"), page)?;
    std::fs::write(web.join("admin/index.html"), page)?;
    std::fs::write(web.join("player/tv.html"), "<!doctype html><script>start()</script>")?;
    std::fs::write(web.join("player/logo.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")?;
    let mut config = test_config(temp.path());
    config.web_asset_dir = Some(web);
    let app = Arc::new(App::new(config)?);
    let from = |peer: [u8; 4]| {
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((peer, 4600))))
    };
    let home = from([192, 168, 1, 50]);
    let ask = async |path: &str, user_agent: &str| -> Result<axum::http::HeaderMap> {
        let request = Request::builder().uri(path).header("user-agent", user_agent).body(Body::empty())?;
        let response = home.clone().oneshot(request).await?;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff", "{path}");
        assert_eq!(response.headers()["referrer-policy"], "same-origin", "{path}");
        Ok(response.headers().clone())
    };
    const TV: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.0) Chrome/76.0.3809.146 TV Safari/537.36";
    // `printf 'start()' | openssl dgst -sha256 -binary | base64`
    const START: &str = "'sha256-DIm7WJS6ZKDYe5qFLPy+h4JFI9Bol5QmYC57mt3Fb00='";
    for (path, user_agent, scripts) in [
        ("/player/", "", "'self' 'wasm-unsafe-eval'".to_string()),
        ("/player/movies/arrival", "", "'self' 'wasm-unsafe-eval'".to_string()),
        ("/player/index.html", "", "'self' 'wasm-unsafe-eval'".to_string()),
        ("/admin/users", "", "'self' 'wasm-unsafe-eval'".to_string()),
        ("/player/", TV, format!("'self' 'wasm-unsafe-eval' 'unsafe-eval' {START}")),
        ("/player/tv.html", "", format!("'self' 'wasm-unsafe-eval' 'unsafe-eval' {START}")),
    ] {
        let headers = ask(path, user_agent).await?;
        let policy = headers["content-security-policy"].to_str()?;
        assert!(policy.contains(&format!("; script-src {scripts}; ")), "{path}: {policy}");
        assert!(policy.starts_with("default-src 'self'; "), "{path}: {policy}");
        assert!(policy.ends_with("; frame-ancestors 'self'"), "{path}: {policy}");
        assert_eq!(headers["x-frame-options"], "SAMEORIGIN", "{path}");
        assert_eq!(headers["cache-control"], "no-store", "{path}");
    }
    let json = ask("/api/volt/handshake", "").await?;
    assert_eq!(json["content-type"], "application/json");
    assert!(!json.contains_key("content-security-policy"));
    let picture = ask("/player/logo.svg", "").await?;
    assert_eq!(picture["content-type"], "image/svg+xml");
    assert_eq!(picture["content-security-policy"], "default-src 'none'; style-src 'unsafe-inline'; sandbox");

    let playground = |router: axum::Router, forwarded: Option<&'static str>| {
        let mut request = Request::builder().uri("/playground");
        if let Some(address) = forwarded {
            request = request.header("x-forwarded-for", address);
        }
        router.oneshot(request.body(Body::empty()).unwrap())
    };
    let local = playground(from([127, 0, 0, 1]), None).await?;
    assert_eq!(local.status(), StatusCode::OK);
    assert_eq!(local.headers()["content-security-policy"], "frame-ancestors 'self'");
    assert_eq!(local.headers()["x-frame-options"], "SAMEORIGIN");
    for (peer, forwarded) in [
        ([192, 168, 1, 50], None),
        ([203, 0, 113, 9], None),
        ([127, 0, 0, 1], Some("192.168.1.50")),
        ([127, 0, 0, 1], Some("203.0.113.9")),
        ([127, 0, 0, 1], Some("127.0.0.1")),
        ([203, 0, 113, 9], Some("127.0.0.1")),
    ] {
        let refused = playground(from(peer), forwarded).await?;
        assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{peer:?} {forwarded:?}");
        assert!(to_bytes(refused.into_body(), usize::MAX).await?.is_empty());
    }
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_counts_consumed_bytes_by_socket_peer_and_protects_viewing_history() -> Result<()> {
    let temp = tempdir()?;
    let app = Arc::new(App::new(test_config(temp.path()))?);
    let router = build_router(app.clone());
    let mut expected = Vec::new();
    for ip in ["192.168.1.12:1234", "8.8.8.8:1234"] {
        let peer: std::net::SocketAddr = ip.parse()?;
        let response = router.clone().oneshot(Request::builder().uri("/health")
            .extension(axum::extract::ConnectInfo(peer)).body(Body::empty())?).await?;
        assert_eq!(response.status(), StatusCode::OK);
        expected.push(to_bytes(response.into_body(), 65536).await?.len() as f64);
    }
    let peer: std::net::SocketAddr = "192.168.1.12:1234".parse()?;
    let response = router.oneshot(Request::builder().method("HEAD").uri("/health")
        .extension(axum::extract::ConnectInfo(peer)).body(Body::empty())?).await?;
    assert!(to_bytes(response.into_body(), 65536).await?.is_empty());
    app.operations_service().flush_dirty_buckets()?;
    let history = app.upload_history(&app.system_actor(), OperationsHistoryInput { start_ms: None, end_ms: None })?;
    let local: f64 = history.iter().map(|point| point.local_bytes_per_sec * 60.0).sum();
    let remote: f64 = history.iter().map(|point| point.remote_bytes_per_sec * 60.0).sum();
    assert_eq!(local, expected[0]);
    assert_eq!(remote, expected[1]);
    let restarted = App::new(test_config(temp.path()))?;
    assert!(!restarted.upload_history(&restarted.system_actor(), OperationsHistoryInput { start_ms: None, end_ms: None })?.is_empty());
    let schema = build_schema(app.clone());
    let denied = schema.execute(GraphqlRequest::new("{ viewingHistory viewerOverview viewerHistory(userId: \"00000000-0000-0000-0000-000000000001\") uploadHistory(input: {}) }")).await;
    assert!(!denied.errors.is_empty());
    let allowed = schema.execute(GraphqlRequest::new("{ viewingHistory viewerOverview viewerHistory(userId: \"00000000-0000-0000-0000-000000000001\") uploadHistory(input: {}) }")
        .data(RequestActor { actor: app.system_actor() })).await;
    assert!(allowed.errors.is_empty(), "{:?}", allowed.errors);
    let value = allowed.data.into_json()?;
    assert_eq!(value["viewingHistory"], serde_json::json!([]));
    assert_eq!(value["viewerOverview"], serde_json::json!([]));
    assert_eq!(value["viewerHistory"]["sessions"], serde_json::json!([]));
    Ok(())
}
