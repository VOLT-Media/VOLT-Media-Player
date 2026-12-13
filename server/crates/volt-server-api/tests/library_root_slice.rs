use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use async_graphql::Request;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::App;
use volt_server_core::AppConfig;
use volt_server_core::persistence::datastore::DatastoreEngine;

const NATIVE_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/native/volt-client-native/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/library/graphql.rs")
);
const WASM_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/wasm/volt-client-wasm/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/library/graphql.rs")
);

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config
}

fn test_schema_with_config(config: AppConfig) -> Result<(Arc<App>, volt_server_api::VoltSchema)> {
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    Ok((app, schema))
}

fn assert_datastore_engine(app: &App, expected_engine: DatastoreEngine) {
    assert_eq!(app.datastore().engine(), expected_engine);
}

fn library_base(config: &AppConfig) -> std::path::PathBuf {
    config
        .database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf()
}

fn admin_request(app: &Arc<App>, query: &str) -> Request {
    Request::new(query).data(RequestActor {
        actor: app.system_actor(),
    })
}

fn extract_client_graphql_operation<'a>(source: &'a str, operation_name: &str) -> Result<&'a str> {
    let query_marker = format!("query {operation_name} ");
    let query_marker_with_vars = format!("query {operation_name}(");
    let mutation_marker = format!("mutation {operation_name} ");
    let mutation_marker_with_vars = format!("mutation {operation_name}(");
    let subscription_marker = format!("subscription {operation_name} ");
    let subscription_marker_with_vars = format!("subscription {operation_name}(");
    let operation_start = source
        .find(&query_marker)
        .or_else(|| source.find(&query_marker_with_vars))
        .or_else(|| source.find(&mutation_marker))
        .or_else(|| source.find(&mutation_marker_with_vars))
        .or_else(|| source.find(&subscription_marker))
        .or_else(|| source.find(&subscription_marker_with_vars))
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
    schema: &volt_server_api::VoltSchema,
    app: &Arc<App>,
    client_name: &str,
    client_source: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    let operation = extract_client_graphql_operation(client_source, operation_name)?;
    let response = schema
        .execute(
            Request::new(operation)
                .variables(async_graphql::Variables::from_json(variables))
                .data(RequestActor {
                    actor: app.system_actor(),
                }),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "{client_name} client library-root operation {operation_name} failed: {:?}",
            response.errors
        );
    }
    Ok(response.data.into_json()?)
}

async fn execute_wasm_client_operation(
    schema: &volt_server_api::VoltSchema,
    app: &Arc<App>,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    execute_client_operation(
        schema,
        app,
        "wasm",
        WASM_CLIENT_SOURCE,
        operation_name,
        variables,
    )
    .await
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

#[tokio::test]
async fn add_library_root_returns_the_created_root() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_add",
        "library root add",
        |config, expected_engine| async move {
            add_library_root_returns_the_created_root_case(config, expected_engine).await
        },
    )
    .await
}

async fn add_library_root_returns_the_created_root_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "movies")?;

    let response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "Movies", path: {movies_path} }}) {{
                id
                name
                path
              }}
            }}
            "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["addLibraryRoot"]["name"], "Movies");
    assert_eq!(json["addLibraryRoot"]["path"], movies_path);
    assert!(
        json["addLibraryRoot"]["id"]
            .as_str()
            .unwrap_or_default()
            .len()
            > 10
    );

    let client_movies_path = create_library_path(&base, "client-movies")?;
    let client_json = execute_wasm_client_operation(
        &schema,
        &app,
        "AddLibraryRoot",
        serde_json::json!({
            "input": {
                "name": "Client Movies",
                "path": client_movies_path.clone()
            }
        }),
    )
    .await?;
    assert_eq!(client_json["addLibraryRoot"]["name"], "Client Movies");
    assert_eq!(client_json["addLibraryRoot"]["path"], client_movies_path);
    assert!(
        client_json["addLibraryRoot"]["id"]
            .as_str()
            .unwrap_or_default()
            .len()
            > 10
    );

    let native_movies_path = create_library_path(&base, "native-movies")?;
    let native_json = execute_client_operation(
        &schema,
        &app,
        "native",
        NATIVE_CLIENT_SOURCE,
        "AddLibraryRoot",
        serde_json::json!({
            "input": {
                "name": "Native Movies",
                "path": native_movies_path.clone()
            }
        }),
    )
    .await?;
    assert_eq!(native_json["addLibraryRoot"]["name"], "Native Movies");
    assert_eq!(native_json["addLibraryRoot"]["path"], native_movies_path);
    assert!(native_json["addLibraryRoot"]["scanJobId"].is_string());
    Ok(())
}

#[tokio::test]
async fn library_roots_returns_persisted_roots() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_query",
        "library root query",
        |config, expected_engine| async move {
            library_roots_returns_persisted_roots_case(config, expected_engine).await
        },
    )
    .await
}

async fn library_roots_returns_persisted_roots_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "movies")?;

    schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "Movies", path: {movies_path} }}) {{
                id
              }}
            }}
            "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;

    let response = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              libraryRoots {
                id
                name
                path
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["libraryRoots"][0]["name"], "Movies");
    assert_eq!(json["libraryRoots"][0]["path"], movies_path);
    Ok(())
}

#[tokio::test]
async fn library_root_lifecycle_mutations_update_roots_and_publish_events() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_lifecycle",
        "library root lifecycle",
        |config, expected_engine| async move {
            library_root_lifecycle_mutations_update_roots_and_publish_events_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn library_root_lifecycle_mutations_update_roots_and_publish_events_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "lifecycle-movies")?;
    let archive_path = create_library_path(&base, "lifecycle-archive")?;

    let add_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "Movies", path: {movies_path}, collectionType: "movies" }}) {{
                id
                name
                path
                collectionType
                enabled
              }}
            }}
            "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;
    assert!(add_response.errors.is_empty(), "{:?}", add_response.errors);
    let add_json = add_response.data.into_json()?;
    let root_id = add_json["addLibraryRoot"]["id"]
        .as_str()
        .context("created root id")?;
    assert_eq!(add_json["addLibraryRoot"]["collectionType"], "movies");
    assert_eq!(add_json["addLibraryRoot"]["enabled"], true);

    let mut rename_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &library_events_subscription(Some(root_id)),
    )));
    let rename_next_response = tokio::spawn(async move { rename_stream.next().await });
    tokio::task::yield_now().await;

    let rename_response = schema
        .execute(admin_request(
            &app,
            r#"
            mutation {
              renameLibraryRoot(input: { name: "Movies", newName: "Archive" }) {
                id
                name
                path
                collectionType
                enabled
              }
            }
            "#,
        ))
        .await;
    assert!(
        rename_response.errors.is_empty(),
        "{:?}",
        rename_response.errors
    );
    let rename_json = rename_response.data.into_json()?;
    assert_eq!(rename_json["renameLibraryRoot"]["id"], root_id);
    assert_eq!(rename_json["renameLibraryRoot"]["name"], "Archive");

    let rename_event = tokio::time::timeout(Duration::from_secs(2), rename_next_response)
        .await??
        .expect("typed library root renamed response");
    assert!(rename_event.errors.is_empty(), "{:?}", rename_event.errors);
    let rename_event_json = rename_event.data.into_json()?;
    assert_eq!(
        rename_event_json["libraryEvents"]["eventKind"],
        "ROOT_RENAMED"
    );
    assert_eq!(rename_event_json["libraryEvents"]["rootId"], root_id);
    assert_eq!(
        rename_event_json["libraryEvents"]["root"]["name"],
        "Archive"
    );
    assert_eq!(rename_event_json["libraryEvents"]["previousName"], "Movies");

    let mut path_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &library_events_subscription(Some(root_id)),
    )));
    let path_next_response = tokio::spawn(async move { path_stream.next().await });
    tokio::task::yield_now().await;
    let path_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              updateLibraryRootPath(input: {{ name: "Archive", path: {archive_path} }}) {{
                id
                name
                path
              }}
            }}
            "#,
                archive_path = serde_json::to_string(&archive_path)?,
            ),
        ))
        .await;
    assert!(
        path_response.errors.is_empty(),
        "{:?}",
        path_response.errors
    );
    let path_json = path_response.data.into_json()?;
    assert_eq!(path_json["updateLibraryRootPath"]["path"], archive_path);
    let path_event = tokio::time::timeout(Duration::from_secs(2), path_next_response)
        .await??
        .expect("typed library root path response");
    assert!(path_event.errors.is_empty(), "{:?}", path_event.errors);
    let path_event_json = path_event.data.into_json()?;
    assert_eq!(
        path_event_json["libraryEvents"]["eventKind"],
        "ROOT_PATH_UPDATED"
    );
    assert_eq!(
        path_event_json["libraryEvents"]["root"]["path"],
        archive_path
    );
    assert_eq!(
        path_event_json["libraryEvents"]["previousPath"],
        movies_path
    );

    let mut collection_type_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &library_events_subscription(Some(root_id)),
    )));
    let collection_type_next_response =
        tokio::spawn(async move { collection_type_stream.next().await });
    tokio::task::yield_now().await;
    let collection_type_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              updateLibraryRootCollectionType(input: {{ rootId: "{root_id}", collectionType: "tvshows" }}) {{
                id
                collectionType
              }}
            }}
            "#,
            ),
        ))
        .await;
    assert!(
        collection_type_response.errors.is_empty(),
        "{:?}",
        collection_type_response.errors
    );
    let collection_type_json = collection_type_response.data.into_json()?;
    assert_eq!(
        collection_type_json["updateLibraryRootCollectionType"]["collectionType"],
        "tvshows"
    );
    let collection_type_event =
        tokio::time::timeout(Duration::from_secs(2), collection_type_next_response)
            .await??
            .expect("typed library root collection type response");
    assert!(
        collection_type_event.errors.is_empty(),
        "{:?}",
        collection_type_event.errors
    );
    let collection_type_event_json = collection_type_event.data.into_json()?;
    assert_eq!(
        collection_type_event_json["libraryEvents"]["eventKind"],
        "ROOT_COLLECTION_TYPE_UPDATED"
    );
    assert_eq!(
        collection_type_event_json["libraryEvents"]["previousCollectionType"],
        "movies"
    );
    assert_eq!(
        collection_type_event_json["libraryEvents"]["root"]["collectionType"],
        "tvshows"
    );

    let mut enabled_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &library_events_subscription(Some(root_id)),
    )));
    let enabled_next_response = tokio::spawn(async move { enabled_stream.next().await });
    tokio::task::yield_now().await;
    let enabled_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              updateLibraryRootEnabled(input: {{ rootId: "{root_id}", enabled: false }}) {{
                id
                enabled
              }}
            }}
            "#,
            ),
        ))
        .await;
    assert!(
        enabled_response.errors.is_empty(),
        "{:?}",
        enabled_response.errors
    );
    let enabled_json = enabled_response.data.into_json()?;
    assert_eq!(enabled_json["updateLibraryRootEnabled"]["enabled"], false);
    let enabled_event = tokio::time::timeout(Duration::from_secs(2), enabled_next_response)
        .await??
        .expect("typed library root enabled response");
    assert!(
        enabled_event.errors.is_empty(),
        "{:?}",
        enabled_event.errors
    );
    let enabled_event_json = enabled_event.data.into_json()?;
    assert_eq!(
        enabled_event_json["libraryEvents"]["eventKind"],
        "ROOT_ENABLED_UPDATED"
    );
    assert_eq!(enabled_event_json["libraryEvents"]["previousEnabled"], true);
    assert_eq!(
        enabled_event_json["libraryEvents"]["root"]["enabled"],
        false
    );

    let mut remove_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &library_events_subscription(Some(root_id)),
    )));
    let remove_next_response = tokio::spawn(async move { remove_stream.next().await });
    tokio::task::yield_now().await;
    let remove_response = schema
        .execute(admin_request(
            &app,
            r#"
            mutation {
              removeLibraryRoot(input: { name: "Archive" }) {
                id
                name
                path
              }
            }
            "#,
        ))
        .await;
    assert!(
        remove_response.errors.is_empty(),
        "{:?}",
        remove_response.errors
    );
    let remove_json = remove_response.data.into_json()?;
    assert_eq!(remove_json["removeLibraryRoot"]["id"], root_id);
    assert_eq!(remove_json["removeLibraryRoot"]["name"], "Archive");
    let remove_event = tokio::time::timeout(Duration::from_secs(2), remove_next_response)
        .await??
        .expect("typed library root removed response");
    assert!(remove_event.errors.is_empty(), "{:?}", remove_event.errors);
    let remove_event_json = remove_event.data.into_json()?;
    assert_eq!(
        remove_event_json["libraryEvents"]["eventKind"],
        "ROOT_REMOVED"
    );
    assert_eq!(remove_event_json["libraryEvents"]["rootId"], root_id);
    assert_eq!(remove_event_json["libraryEvents"]["root"]["id"], root_id);

    let query = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              libraryRoots {
                id
              }
            }
            "#,
        ))
        .await;
    assert!(query.errors.is_empty(), "{:?}", query.errors);
    assert_eq!(
        query.data.into_json()?["libraryRoots"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    Ok(())
}

#[tokio::test]
async fn events_subscription_receives_library_root_added_after_the_mutation() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_events",
        "library root events",
        |config, expected_engine| async move {
            events_subscription_receives_library_root_added_after_the_mutation_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn events_subscription_receives_library_root_added_after_the_mutation_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "movies")?;
    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
            sequence
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut library_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          libraryEvents {
            sequence
            occurredAtMs
            eventKind
            rootId
            root {
              id
              name
              path
              collectionType
              enabled
            }
            previousName
            previousPath
            previousCollectionType
            previousEnabled
            scan {
              rootId
            }
          }
        }
        "#,
    )));
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let mutation = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "Movies", path: {movies_path} }}) {{
                id
                name
                path
              }}
            }}
            "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;
    assert!(mutation.errors.is_empty());
    let mutation_json = mutation.data.into_json()?;
    let root_id = mutation_json["addLibraryRoot"]["id"]
        .as_str()
        .context("created root id")?;

    let library_response = tokio::time::timeout(Duration::from_secs(2), library_next_response)
        .await??
        .expect("typed library subscription response");
    assert!(library_response.errors.is_empty());
    let library_json = library_response.data.into_json()?;
    let library_event = &library_json["libraryEvents"];
    assert!(library_event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(library_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(library_event["eventKind"], "ROOT_ADDED");
    assert_eq!(library_event["rootId"], root_id);
    assert_eq!(library_event["root"]["id"], root_id);
    assert_eq!(library_event["root"]["name"], "Movies");
    assert_eq!(library_event["root"]["path"], movies_path);
    assert_eq!(library_event["root"]["enabled"], true);
    assert!(library_event["previousName"].is_null());
    assert!(library_event["scan"].is_null());

    let response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("subscription response");
    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(
        json["events"]["topic"],
        volt_model::library::LIBRARY_ROOT_ADDED_TOPIC
    );

    let payload: volt_model::library::LibraryRootAdded =
        serde_json::from_str(json["events"]["payloadJson"].as_str().unwrap_or_default())?;
    assert_eq!(payload.root.name, "Movies");

    let history_json = execute_wasm_client_operation(
        &schema,
        &app,
        "LoadLibraryEventHistory",
        serde_json::json!({
            "input": {
                "afterSequence": 0,
                "limit": 10,
                "filter": {
                    "rootId": root_id
                }
            }
        }),
    )
    .await?;
    let history = history_json["libraryEventHistory"]
        .as_array()
        .context("library event history")?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["eventKind"], "ROOT_ADDED");
    assert_eq!(history[0]["rootId"], root_id);
    assert_eq!(history[0]["root"]["name"], "Movies");
    assert!(history[0]["scan"].is_null());
    Ok(())
}

#[tokio::test]
async fn library_events_subscription_receives_root_scanned_after_the_mutation() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_scan_events",
        "library root scan events",
        |config, expected_engine| async move {
            library_events_subscription_receives_root_scanned_after_the_mutation_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn library_events_subscription_receives_root_scanned_after_the_mutation_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "scan-movies")?;

    let add_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "Movies", path: {movies_path} }}) {{
                id
              }}
            }}
            "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;
    assert!(add_response.errors.is_empty());
    let add_json = add_response.data.into_json()?;
    let root_id = add_json["addLibraryRoot"]["id"]
        .as_str()
        .context("created root id")?;

    let library_events_operation =
        extract_client_graphql_operation(WASM_CLIENT_SOURCE, "LibraryEvents")?;
    let mut library_stream = Box::pin(
        schema.clone().execute_stream(
            Request::new(library_events_operation)
                .variables(async_graphql::Variables::from_json(
                    serde_json::json!({ "filter": { "rootId": root_id } }),
                ))
                .data(RequestActor {
                    actor: app.system_actor(),
                }),
        ),
    );
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let native_scan_json = execute_client_operation(
        &schema,
        &app,
        "native",
        NATIVE_CLIENT_SOURCE,
        "ScanLibraryRoot",
        serde_json::json!({ "rootId": root_id }),
    )
    .await?;
    assert_eq!(native_scan_json["scanLibraryRoot"]["rootId"], root_id);

    let wasm_scan_json = execute_wasm_client_operation(
        &schema,
        &app,
        "ScanLibraryRoot",
        serde_json::json!({ "rootId": root_id }),
    )
    .await?;
    assert_eq!(wasm_scan_json["scanLibraryRoot"]["rootId"], root_id);
    assert_eq!(wasm_scan_json["scanLibraryRoot"]["discoveredSources"], 0);
    assert_eq!(wasm_scan_json["scanLibraryRoot"]["unavailableSources"], 0);
    assert_eq!(wasm_scan_json["scanLibraryRoot"]["pendingProbeSources"], 0);

    let library_response = tokio::time::timeout(Duration::from_secs(2), library_next_response)
        .await??
        .expect("typed library scan subscription response");
    assert!(library_response.errors.is_empty());
    let library_json = library_response.data.into_json()?;
    let library_event = &library_json["libraryEvents"];
    assert_eq!(library_event["eventKind"], "ROOT_SCANNED");
    assert_eq!(library_event["rootId"], root_id);
    assert_eq!(library_event["root"]["id"], root_id);
    assert_eq!(library_event["scan"]["rootId"], root_id);
    assert_eq!(library_event["scan"]["discoveredSources"], 0);
    assert_eq!(library_event["scan"]["pendingProbeSources"], 0);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_ROOT_SCANNED_TOPIC)
    );
    Ok(())
}

#[tokio::test]
async fn library_events_subscription_receives_sources_probed_after_the_mutation() -> Result<()> {
    run_datastore_case(
        "volt_api_library_sources_probed_events",
        "library sources probed events",
        |config, expected_engine| async move {
            library_events_subscription_receives_sources_probed_after_the_mutation_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn library_events_subscription_receives_sources_probed_after_the_mutation_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let mut library_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          libraryEvents {
            sequence
            occurredAtMs
            eventKind
            rootId
            scan {
              rootId
            }
            sourcesProbe {
              attemptedSources
              succeededSources
              failedSources
              lastProbedSourceId
            }
          }
        }
        "#,
    )));
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let response = schema
        .execute(admin_request(
            &app,
            r#"
            mutation {
              probePendingLibrarySources(limit: 1) {
                attemptedSources
                succeededSources
                failedSources
                lastProbedSourceId
              }
            }
            "#,
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    assert_eq!(json["probePendingLibrarySources"]["attemptedSources"], 0);
    assert_eq!(json["probePendingLibrarySources"]["succeededSources"], 0);
    assert_eq!(json["probePendingLibrarySources"]["failedSources"], 0);
    assert!(json["probePendingLibrarySources"]["lastProbedSourceId"].is_null());

    let library_response = tokio::time::timeout(Duration::from_secs(2), library_next_response)
        .await??
        .expect("typed library sources probed subscription response");
    assert!(library_response.errors.is_empty());
    let library_json = library_response.data.into_json()?;
    let library_event = &library_json["libraryEvents"];
    assert!(library_event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(library_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(library_event["eventKind"], "SOURCES_PROBED");
    assert!(library_event["rootId"].is_null());
    assert!(library_event["scan"].is_null());
    assert_eq!(library_event["sourcesProbe"]["attemptedSources"], 0);
    assert_eq!(library_event["sourcesProbe"]["succeededSources"], 0);
    assert_eq!(library_event["sourcesProbe"]["failedSources"], 0);
    assert!(library_event["sourcesProbe"]["lastProbedSourceId"].is_null());
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_SOURCES_PROBED_TOPIC)
    );
    Ok(())
}

#[tokio::test]
async fn events_subscription_requires_an_authenticated_admin_session() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_event_auth",
        "library root event auth",
        |config, expected_engine| async move {
            events_subscription_requires_an_authenticated_admin_session_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn events_subscription_requires_an_authenticated_admin_session_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let mut stream = Box::pin(schema.execute_stream(Request::new(
        r#"
        subscription {
          events {
            topic
          }
        }
        "#,
    )));

    let response = stream.next().await.expect("subscription response");

    assert!(!response.errors.is_empty());
    assert!(
        response.errors[0]
            .message
            .contains("authenticated admin session")
    );
    Ok(())
}

#[tokio::test]
async fn query_then_subscribe_flow_works_for_bootstrap_and_live_change() -> Result<()> {
    run_datastore_case(
        "volt_api_library_root_query_subscribe",
        "library root query then subscribe",
        |config, expected_engine| async move {
            query_then_subscribe_flow_works_for_bootstrap_and_live_change_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn query_then_subscribe_flow_works_for_bootstrap_and_live_change_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let tv_path = create_library_path(&base, "tv")?;

    let empty_query = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              libraryRoots {
                id
              }
            }
            "#,
        ))
        .await;
    assert!(empty_query.errors.is_empty());
    assert_eq!(
        empty_query.data.into_json()?["libraryRoots"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mutation = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
            mutation {{
              addLibraryRoot(input: {{ name: "TV", path: {tv_path} }}) {{
                id
              }}
            }}
            "#,
                tv_path = serde_json::to_string(&tv_path)?,
            ),
        ))
        .await;
    assert!(mutation.errors.is_empty());

    let subscription_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("subscription response");
    assert!(subscription_response.errors.is_empty());
    assert_eq!(
        subscription_response.data.into_json()?["events"]["topic"],
        volt_model::library::LIBRARY_ROOT_ADDED_TOPIC
    );

    let query = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              libraryRoots {
                name
                path
              }
            }
            "#,
        ))
        .await;
    assert!(query.errors.is_empty());
    let json = query.data.into_json()?;
    assert_eq!(json["libraryRoots"][0]["name"], "TV");
    assert_eq!(json["libraryRoots"][0]["path"], tv_path);
    Ok(())
}

fn library_events_subscription(root_id: Option<&str>) -> String {
    let filter = root_id
        .map(|root_id| format!(r#"(filter: {{ rootId: "{root_id}" }})"#))
        .unwrap_or_default();
    format!(
        r#"
        subscription {{
          libraryEvents{filter} {{
            sequence
            occurredAtMs
            eventKind
            rootId
            root {{
              id
              name
              path
              collectionType
              enabled
            }}
            previousName
            previousPath
            previousCollectionType
            previousEnabled
            scan {{
              rootId
              discoveredSources
              movedSources
              changedSources
              unavailableSources
              unchangedSources
              pendingProbeSources
            }}
          }}
        }}
        "#
    )
}

async fn run_datastore_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    run(
        test_config(temp.path().join("volt.sqlite3")),
        DatastoreEngine::Sqlite,
    )
    .await?;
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
        let mut config = test_config(temp.path().join("volt.sqlite3"));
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

#[tokio::test]
async fn managed_library_configuration_is_atomic_and_preserves_folder_order() -> Result<()> {
    use serde_json::json;

    let temp = tempdir()?;
    let (app, schema) = test_schema_with_config(test_config(temp.path().join("volt.sqlite3")))?;
    let first = create_library_path(temp.path(), "z-first")?;
    let second = create_library_path(temp.path(), "a-second")?;
    let other = create_library_path(temp.path(), "other")?;
    let configure = |input| {
        admin_request(
            &app,
            "mutation($input: ConfigureLibraryRootInput!) {
            configureLibraryRoot(input: $input) { id name collectionType path paths }
        }",
        )
        .variables(async_graphql::Variables::from_json(json!({"input":input})))
    };
    let create = schema
        .execute(configure(json!({"name":"First","paths":[first,second]})))
        .await;
    assert!(create.errors.is_empty(), "{:?}", create.errors);
    let created = create.data.into_json()?["configureLibraryRoot"].clone();
    assert_eq!(created["paths"], json!([first, second]));
    let id = &created["id"];
    let create_other = schema
        .execute(configure(json!({"name":"Other","paths":[other]})))
        .await;
    assert!(create_other.errors.is_empty(), "{:?}", create_other.errors);
    let conflict = schema
        .execute(configure(
            json!({"id":id,"name":"Changed","collectionType":"youtube","paths":[second,other]}),
        ))
        .await;
    assert!(!conflict.errors.is_empty());
    let roots = schema
        .execute(admin_request(
            &app,
            "{ libraryRootPipelineSummaries { root { id name collectionType path paths } } }",
        ))
        .await;
    assert!(roots.errors.is_empty(), "{:?}", roots.errors);
    let roots = roots.data.into_json()?;
    assert!(
        roots["libraryRootPipelineSummaries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|summary| summary["root"] == created)
    );
    std::fs::remove_dir(&first)?;
    let edit = schema
        .execute(configure(
            json!({"id":id,"name":"Changed","collectionType":"youtube","paths":[second,first]}),
        ))
        .await;
    assert!(edit.errors.is_empty(), "{:?}", edit.errors);
    let updated = &edit.data.into_json()?["configureLibraryRoot"];
    assert_eq!(updated["id"], *id);
    assert_eq!(updated["paths"], json!([second, first]));
    assert_eq!(updated["path"], second);
    let delete = |id| {
        admin_request(&app, "mutation($id: String!) { deleteLibraryRoot(id:$id) }")
            .variables(async_graphql::Variables::from_json(json!({"id":id})))
    };
    assert_eq!(
        schema.execute(delete(id)).await.data.into_json()?["deleteLibraryRoot"],
        true
    );
    assert_eq!(
        schema.execute(delete(id)).await.data.into_json()?["deleteLibraryRoot"],
        false
    );
    assert!(std::path::Path::new(&second).is_dir());
    Ok(())
}
