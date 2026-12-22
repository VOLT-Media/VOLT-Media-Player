use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use async_graphql::Request;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_model::identity::ids::{EpisodeId, MovieId, SeasonId, SeriesId};
use volt_model::library::{
    EpisodeMetadataUpdated, MetadataEnrichmentState, MovieMetadataUpdated, SeasonMetadataUpdated,
    SeriesMetadataUpdated,
};
use volt_model::personalization::{USER_ITEM_DATA_UPDATED_TOPIC, UserItemDataUpdated};
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{ResolvedExternalRef, ResolvedMovieMetadata};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const NATIVE_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/native/volt-client-native/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/playback/graphql.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/library/graphql.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/personalization/graphql.rs")
);
const WASM_CLIENT_SOURCE: &str = concat!(
    include_str!("../../../../client/bindings/wasm/volt-client-wasm/src/lib.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/playback/graphql.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/library/graphql.rs"),
    "\n",
    include_str!("../../../../client/core/volt-client-core/src/personalization/graphql.rs")
);
const CLIENT_LIBRARY_GRAPHQL_SOURCE: &str =
    include_str!("../../../../client/core/volt-client-core/src/library/graphql.rs");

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

fn store_library_repository(app: &Arc<App>) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    Err(anyhow::anyhow!("app datastore is not configured"))
}

/// One runtime for all direct database work. A pooled PostgreSQL connection stops answering once
/// the runtime that opened it is gone, so a runtime per call would break the next test step.
fn sql_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("test database runtime")
    });
    &RUNTIME
}

fn wait_for_sql<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-test-sql-runtime".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("sql runtime thread panicked"))?;
    }

    sql_runtime().block_on(future)
}

fn admin_request(app: &Arc<App>, query: &str) -> Request {
    request_with_actor(query, app.system_actor())
}

fn request_with_actor(query: &str, actor: ActorContext) -> Request {
    Request::new(query).data(RequestActor { actor })
}

fn extract_graphql_operation<'a>(source: &'a str, operation_name: &str) -> Result<&'a str> {
    let markers = [
        format!("query {operation_name}"),
        format!("mutation {operation_name}"),
    ];
    let operation_start = markers
        .iter()
        .find_map(|marker| {
            source.match_indices(marker).find_map(|(start, marker)| {
                let next = source[start + marker.len()..].chars().next();
                if next
                    .map(|ch| ch != '_' && !ch.is_ascii_alphanumeric())
                    .unwrap_or(true)
                {
                    Some(start)
                } else {
                    None
                }
            })
        })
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
    actor: &ActorContext,
    source_label: &str,
    source: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    // The native and web library documents are assembled by concat! and carry
    // different selections. Execute each binding's complete document.
    let operation = match (operation_name, source_label) {
        ("LoadPlayerLibrary", "native") => volt_client_core::library::graphql::LOAD_PLAYER_LIBRARY_QUERY,
        ("LoadPlayerLibrary", "wasm") => volt_client_core::library::graphql::LOAD_WEB_PLAYER_LIBRARY_QUERY,
        _ => extract_graphql_operation(source, operation_name)?,
    };
    let response = schema
        .execute(
            request_with_actor(operation, actor.clone())
                .variables(async_graphql::Variables::from_json(variables)),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "{source_label} client operation {operation_name} failed: {:?}",
            response.errors
        );
    }
    Ok(response.data.into_json()?)
}

async fn assert_client_query_executes(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    source_label: &str,
    source: &str,
    operation_name: &str,
    variables: serde_json::Value,
) -> Result<()> {
    execute_client_operation(
        schema,
        actor,
        source_label,
        source,
        operation_name,
        variables,
    )
    .await?;
    Ok(())
}

async fn assert_player_client_queries_execute(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    source_label: &str,
    source: &str,
    playable_ref: &str,
    item_ref: &str,
) -> Result<()> {
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayerLibraries",
        serde_json::json!({}),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayerHome",
        serde_json::json!({}),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayerLibrary",
        serde_json::json!({ "slug": "films", "page": null }),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayerTitle",
        serde_json::json!({
            "librarySlug": "shows",
            "titleSlug": "station-eleven"
        }),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayerSeason",
        serde_json::json!({
            "librarySlug": "shows",
            "titleSlug": "station-eleven",
            "seasonSlug": "season-1"
        }),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadPlayableForWatch",
        serde_json::json!({ "playableRef": playable_ref }),
    )
    .await?;
    assert_client_query_executes(
        schema,
        actor,
        source_label,
        source,
        "LoadUserItemData",
        serde_json::json!({ "itemRef": item_ref }),
    )
    .await?;
    if source_label == "native" {
        assert_client_query_executes(
            schema,
            actor,
            source_label,
            source,
            "LoadPlayerSearch",
            serde_json::json!({ "query": "station", "page": null }),
        )
        .await?;
    }
    Ok(())
}

fn authenticated_actor(app: &Arc<App>) -> Result<ActorContext> {
    app.bootstrap_owner("owner", "Owner", "password")?;
    let session = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "password".to_string(),
        device: DeviceRegistration {
            client_device_id: "volt-library-catalog-tests".to_string(),
            name: "Volt API tests".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&session.access_token, false)
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn create_media_file(root: &str, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let path = std::path::Path::new(root).join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn local_movie_metadata(title: &str, release_year: Option<u16>) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: None,
        summary: None,
        release_year,
        poster_url: None,
        runtime_ms: None,
        status: None,
        studio: None,
        genres: Vec::new(),
        language: None,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::LocalFallback,
        provider: None,
        enriched_at_ms: 0,
    }
}

fn smg_movie_metadata(title: &str, release_year: Option<u16>) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: Some(format!("{title}, The")),
        summary: Some("An enriched movie summary.".to_string()),
        release_year,
        poster_url: Some("https://images.example.test/poster.jpg".to_string()),
        runtime_ms: Some(6_900_000),
        status: Some("released".to_string()),
        studio: Some("Paramount".to_string()),
        genres: Vec::new(),
        language: Some("eng".to_string()),
        external_refs: vec![
            ResolvedExternalRef {
                namespace: "tvdb".to_string(),
                value: "123".to_string(),
            },
            ResolvedExternalRef {
                namespace: "imdb".to_string(),
                value: "tt2543164".to_string(),
            },
        ],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("smg".to_string()),
        enriched_at_ms: 1_700_000_000_000,
    }
}

fn seed_incomplete_movie_and_series(
    app: &Arc<App>,
    database_path: &std::path::Path,
    root_name: &str,
) -> Result<(MovieId, SeriesId)> {
    let root_path = create_library_path(
        database_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new(".")),
        root_name,
    )?;
    let root = app.add_library_root(
        &app.system_actor(),
        volt_server_core::library::commands::AddLibraryRoot {
            name: root_name.to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let movie_id = MovieId::new();
    let series_id = SeriesId::new();
    let movie_id_text = movie_id.to_string();
    let series_id_text = series_id.to_string();
    let root_id_text = root.id.to_string();
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let root_id_text_for_series = root_id_text.clone();
        wait_for_sql(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Hidden Movie', null, 2024, 0, ?3, ?3)",
            )
            .bind(movie_id_text)
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (
                    series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Hidden Series', null, 0, ?3, ?3)",
            )
            .bind(series_id_text)
            .bind(root_id_text_for_series)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        let root_id_text_for_series = root_id_text.clone();
        wait_for_sql(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Hidden Movie', null, 2024, false, $3, $3)",
            )
            .bind(movie_id_text)
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (
                    series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Hidden Series', null, false, $3, $3)",
            )
            .bind(series_id_text)
            .bind(root_id_text_for_series)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        return Err(anyhow::anyhow!("app datastore is not configured"));
    }

    Ok((movie_id, series_id))
}

#[tokio::test]
async fn library_roots_expose_scan_job_ids() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_scan_job",
        "library catalog scan job",
        |config, expected_engine| async move {
            library_roots_expose_scan_job_ids_case(config, expected_engine).await
        },
    )
    .await
}

async fn library_roots_expose_scan_job_ids_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let movies_path = create_library_path(&base, "movies")?;

    let mutation = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                mutation {{
                  addLibraryRoot(input: {{ name: "Movies", path: {movies_path} }}) {{
                    id
                    scanJobId
                  }}
                }}
                "#,
                movies_path = serde_json::to_string(&movies_path)?,
            ),
        ))
        .await;

    assert!(mutation.errors.is_empty());
    let json = mutation.data.into_json()?;
    let root_id = json["addLibraryRoot"]["id"].as_str().unwrap_or_default();
    let scan_job_id = json["addLibraryRoot"]["scanJobId"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(scan_job_id, format!("library.scan_root.{root_id}"));
    Ok(())
}

#[tokio::test]
async fn library_ingest_candidates_query_returns_discovered_sources() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_candidates",
        "library ingest candidates",
        |config, expected_engine| async move {
            library_ingest_candidates_query_returns_discovered_sources_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn library_ingest_candidates_query_returns_discovered_sources_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "First Movie.mp4", b"video bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  libraryIngestCandidates(rootId: "{root_id}", page: {{ limit: 10, offset: 0 }}) {{
                    totalCount
                    nodes {{
                      id
                      ingestStatus
                      metadataStatus
                      mediaSource {{
                        id
                        path
                        relativePath
                        probeStatus
                      }}
                    }}
                  }}
                }}
                "#,
                root_id = root.id,
            ),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["libraryIngestCandidates"]["totalCount"], 1);
    let candidates = json["libraryIngestCandidates"]["nodes"]
        .as_array()
        .expect("candidate array");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["ingestStatus"], "DISCOVERED");
    assert_eq!(candidates[0]["metadataStatus"], "PENDING");
    assert_eq!(candidates[0]["mediaSource"]["probeStatus"], "PENDING");
    assert!(
        candidates[0]["mediaSource"]["path"]
            .as_str()
            .unwrap_or_default()
            .ends_with("First Movie.mp4")
    );

    assert_client_query_executes(
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadLibraryRoots",
        serde_json::json!({}),
    )
    .await?;
    assert_client_query_executes(
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadLibraryRoots",
        serde_json::json!({}),
    )
    .await?;
    assert_client_query_executes(
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "LoadLibraryIngestCandidates",
        serde_json::json!({ "rootId": root.id, "page": null }),
    )
    .await?;
    assert_client_query_executes(
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "LoadLibraryIngestCandidates",
        serde_json::json!({ "rootId": root.id, "page": null }),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn library_ingest_candidates_query_honors_pagination() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_candidates_page",
        "library ingest candidate pagination",
        |config, expected_engine| async move {
            library_ingest_candidates_query_honors_pagination_case(config, expected_engine).await
        },
    )
    .await
}

async fn library_ingest_candidates_query_honors_pagination_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "First Movie.mp4", b"first bytes")?;
    create_media_file(&root_path, "Second Movie.mp4", b"second bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  libraryIngestCandidates(rootId: "{root_id}", page: {{ limit: 1, offset: 1 }}) {{
                    totalCount
                    nodes {{
                      mediaSource {{
                        path
                      }}
                    }}
                  }}
                }}
                "#,
                root_id = root.id,
            ),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let connection = &json["libraryIngestCandidates"];
    let nodes = connection["nodes"].as_array().expect("candidate array");

    assert_eq!(connection["totalCount"], 2);
    assert_eq!(nodes.len(), 1);
    assert!(
        nodes[0]["mediaSource"]["path"]
            .as_str()
            .unwrap_or_default()
            .ends_with("Second Movie.mp4")
    );
    Ok(())
}

#[tokio::test]
async fn library_ingest_candidates_query_supports_operator_filters() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_candidate_filters",
        "library ingest candidate filters",
        |config, expected_engine| async move {
            library_ingest_candidates_query_supports_operator_filters_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn library_ingest_candidates_query_supports_operator_filters_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"arrival bytes")?;
    create_media_file(&root_path, "Broken Metadata.mp4", b"broken bytes")?;
    create_media_file(&root_path, "Probe Failure.mp4", b"probe bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let repository = store_library_repository(&app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    let arrival = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Arrival (2016)")
        .expect("arrival candidate");
    let broken = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Broken Metadata")
        .expect("broken candidate");
    let probe_failure = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Probe Failure")
        .expect("probe-failure candidate");

    repository.apply_probe_success(arrival.media_source.id, &stub_technical_details())?;
    repository.resolve_movie_candidate(arrival.id, &local_movie_metadata("Arrival", Some(2016)))?;
    repository.apply_probe_success(broken.media_source.id, &stub_technical_details())?;
    repository.mark_metadata_failed(broken.id)?;
    repository.apply_probe_failure(probe_failure.media_source.id, "ffprobe failed")?;

    let response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  libraryIngestCandidates(
                    rootId: "{root_id}"
                    filter: {{
                      metadataStatus: FAILED
                      probeStatus: READY
                      availability: AVAILABLE
                      search: "broken"
                    }}
                    page: {{ limit: 10, offset: 0 }}
                  ) {{
                    totalCount
                    nodes {{
                      mediaSource {{
                        displayName
                      }}
                      ingestStatus
                      metadataStatus
                      mediaSource {{
                        probeStatus
                      }}
                    }}
                  }}
                }}
                "#,
                root_id = root.id,
            ),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let connection = &json["libraryIngestCandidates"];
    assert_eq!(connection["totalCount"], 1);
    let nodes = connection["nodes"].as_array().expect("candidate array");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["mediaSource"]["displayName"], "Broken Metadata");
    assert_eq!(nodes[0]["metadataStatus"], "FAILED");
    assert_eq!(nodes[0]["mediaSource"]["probeStatus"], "READY");
    Ok(())
}

#[tokio::test]
async fn library_root_pipeline_summaries_query_reports_counts_and_requires_permissions()
-> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_pipeline",
        "library root pipeline summaries",
        |config, expected_engine| async move {
            library_root_pipeline_summaries_query_reports_counts_and_requires_permissions_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn library_root_pipeline_summaries_query_reports_counts_and_requires_permissions_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"arrival bytes")?;
    create_media_file(&root_path, "Broken Metadata.mp4", b"broken bytes")?;
    create_media_file(&root_path, "Probe Failure.mp4", b"probe bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let repository = store_library_repository(&app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    let arrival = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Arrival (2016)")
        .expect("arrival candidate");
    let broken = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Broken Metadata")
        .expect("broken candidate");
    let probe_failure = candidates
        .iter()
        .find(|candidate| candidate.media_source.display_name == "Probe Failure")
        .expect("probe-failure candidate");

    repository.apply_probe_success(arrival.media_source.id, &stub_technical_details())?;
    repository.resolve_movie_candidate(arrival.id, &local_movie_metadata("Arrival", Some(2016)))?;
    repository.apply_probe_success(broken.media_source.id, &stub_technical_details())?;
    repository.mark_metadata_failed(broken.id)?;
    repository.apply_probe_failure(probe_failure.media_source.id, "ffprobe failed")?;

    let response = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              libraryRootPipelineSummaries {
                root {
                  id
                  name
                }
                ingestCounts {
                  total
                  discovered
                  resolved
                  unavailable
                }
                metadataCounts {
                  pending
                  complete
                  failed
                }
                probeCounts {
                  pending
                  ready
                  failed
                }
                seekArtifactCounts {
                  ready
                  pending
                  failed
                }
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let summaries = json["libraryRootPipelineSummaries"]
        .as_array()
        .expect("summary array");
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0]["root"]["id"], root.id.to_string());
    assert_eq!(summaries[0]["root"]["name"], "Movies");
    assert_eq!(summaries[0]["ingestCounts"]["total"], 3);
    assert_eq!(summaries[0]["ingestCounts"]["discovered"], 2);
    assert_eq!(summaries[0]["ingestCounts"]["resolved"], 1);
    assert_eq!(summaries[0]["ingestCounts"]["unavailable"], 0);
    assert_eq!(summaries[0]["metadataCounts"]["pending"], 1);
    assert_eq!(summaries[0]["metadataCounts"]["complete"], 1);
    assert_eq!(summaries[0]["metadataCounts"]["failed"], 1);
    assert_eq!(summaries[0]["probeCounts"]["pending"], 0);
    assert_eq!(summaries[0]["probeCounts"]["ready"], 2);
    assert_eq!(summaries[0]["probeCounts"]["failed"], 1);
    assert_eq!(summaries[0]["seekArtifactCounts"]["ready"], 0);
    assert_eq!(summaries[0]["seekArtifactCounts"]["pending"], 0);
    assert_eq!(summaries[0]["seekArtifactCounts"]["failed"], 0);

    let anonymous = schema
        .execute(
            Request::new(
                r#"
                query {
                  libraryRootPipelineSummaries {
                    root {
                      id
                    }
                  }
                }
                "#,
            )
            .data(RequestActor {
                actor: app.anonymous_actor(false),
            }),
        )
        .await;

    assert!(!anonymous.errors.is_empty());
    Ok(())
}

#[tokio::test]
async fn movies_and_movie_query_expose_resolved_catalog_entries() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_movies",
        "library catalog movies",
        |config, expected_engine| async move {
            movies_and_movie_query_expose_resolved_catalog_entries_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn movies_and_movie_query_expose_resolved_catalog_entries_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"video bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    app.resolve_pending_library_metadata(&actor, 10)?;

    let response = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              movies(page: { limit: 10, offset: 0 }) {
                totalCount
                nodes {
                  id
                  title
                  releaseYear
                }
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let movie_id = json["movies"]["nodes"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    assert_eq!(json["movies"]["totalCount"], 1);
    assert_eq!(json["movies"]["nodes"][0]["title"], "Arrival");
    assert_eq!(json["movies"]["nodes"][0]["releaseYear"], 2016);

    let detail_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  movie(id: "{movie_id}") {{
                    title
                    releaseYear
                    mediaSources {{
                      displayName
                      probeStatus
                    }}
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(detail_response.errors.is_empty());
    let detail_json = detail_response.data.into_json()?;
    assert_eq!(detail_json["movie"]["title"], "Arrival");
    assert_eq!(
        detail_json["movie"]["mediaSources"][0]["displayName"],
        "Arrival (2016)"
    );
    assert_eq!(
        detail_json["movie"]["mediaSources"][0]["probeStatus"],
        "READY"
    );

    assert_client_query_executes(
        &schema,
        &actor,
        "client-core library",
        CLIENT_LIBRARY_GRAPHQL_SOURCE,
        "LoadMovies",
        serde_json::json!({ "page": null }),
    )
    .await?;
    assert_client_query_executes(
        &schema,
        &actor,
        "client-core library",
        CLIENT_LIBRARY_GRAPHQL_SOURCE,
        "LoadMovie",
        serde_json::json!({ "id": movie_id }),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn user_item_data_tracks_favorite_and_played_state() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_user_item_data",
        "library catalog user item data",
        |config, expected_engine| async move {
            user_item_data_tracks_favorite_and_played_state_case(config, expected_engine).await
        },
    )
    .await
}

async fn user_item_data_tracks_favorite_and_played_state_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"video bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    app.resolve_pending_library_metadata(&actor, 10)?;
    let authenticated_actor = authenticated_actor(&app)?;

    let movie_response = schema
        .execute(request_with_actor(
            r#"
            query {
              movies(page: { limit: 1, offset: 0 }) {
                nodes {
                  id
                }
              }
            }
            "#,
            authenticated_actor.clone(),
        ))
        .await;
    assert!(movie_response.errors.is_empty());
    let movie_json = movie_response.data.into_json()?;
    let movie_id = movie_json["movies"]["nodes"][0]["id"]
        .as_str()
        .expect("movie id");
    let item_ref = format!("movie:{movie_id}");
    let playable_ref = item_ref.clone();

    let initial_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                query {{
                  userItemData(itemRef: "{item_ref}") {{
                    itemRef
                    itemKind
                    isFavorite
                    personalRating
                    played
                    playCount
                    lastPlayedAtMs
                    updatedAtMs
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                    }}
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(initial_response.errors.is_empty());
    let initial_json = initial_response.data.into_json()?;
    assert_eq!(initial_json["userItemData"]["itemRef"], item_ref);
    assert_eq!(initial_json["userItemData"]["itemKind"], "MOVIE");
    assert_eq!(initial_json["userItemData"]["isFavorite"], false);
    assert!(initial_json["userItemData"]["personalRating"].is_null());
    assert_eq!(initial_json["userItemData"]["played"], false);
    assert_eq!(initial_json["userItemData"]["playCount"], 0);
    assert!(initial_json["userItemData"]["lastPlayedAtMs"].is_null());
    let initial_artwork = &initial_json["userItemData"]["primaryArtwork"];
    assert_eq!(initial_artwork["itemKind"], "MOVIE");
    assert_eq!(initial_artwork["itemId"], movie_id);
    assert_eq!(initial_artwork["imageType"], "primary");
    assert_eq!(initial_artwork["status"], "MISSING");
    assert!(initial_artwork["source"].is_null());
    assert!(initial_artwork["url"].is_null());
    assert_eq!(initial_json["userItemData"]["updatedAtMs"], 0);

    let playable_initial_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                query {{
                  userItemDataForPlayable(playableRef: "{playable_ref}") {{
                    itemRef
                    itemKind
                    itemId
                    isFavorite
                    played
                    playCount
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(playable_initial_response.errors.is_empty());
    let playable_initial_json = playable_initial_response.data.into_json()?;
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["itemRef"],
        item_ref
    );
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["itemKind"],
        "MOVIE"
    );
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["itemId"],
        movie_id
    );
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["isFavorite"],
        false
    );
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["played"],
        false
    );
    assert_eq!(
        playable_initial_json["userItemDataForPlayable"]["playCount"],
        0
    );

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut user_item_stream = Box::pin(schema.clone().execute_stream(request_with_actor(
        &format!(
            r#"
            subscription {{
              userItemDataEvents(itemRef: "{item_ref}") {{
                sequence
                occurredAtMs
                itemData {{
                  itemRef
                  itemKind
                  itemId
                  isFavorite
                  personalRating
                  played
                  playCount
                  lastPlayedAtMs
                  updatedAtMs
                }}
              }}
            }}
            "#
        ),
        authenticated_actor.clone(),
    )));
    let user_item_next = tokio::spawn(async move { user_item_stream.next().await });
    tokio::task::yield_now().await;

    let favorite_json = execute_client_operation(
        &schema,
        &authenticated_actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "SetUserItemFavorite",
        serde_json::json!({
            "input": {
                "itemRef": item_ref.clone(),
                "isFavorite": true
            }
        }),
    )
    .await?;
    assert_eq!(favorite_json["setUserItemFavorite"]["itemRef"], item_ref);
    assert_eq!(favorite_json["setUserItemFavorite"]["isFavorite"], true);
    assert_eq!(favorite_json["setUserItemFavorite"]["played"], false);
    assert_eq!(favorite_json["setUserItemFavorite"]["playCount"], 0);
    // My List is filtered and paginated on Volt, scoped to the requesting user.
    for (query, offset, count, rows) in [("", 0, 1, 1), ("", 1, 1, 0), ("missing title", 0, 0, 0)] {
        let response = schema.execute(request_with_actor(&format!(
            "query {{ playerSearch(query: {query:?}, favoritesOnly: true, page: {{ limit: 1, offset: {offset} }}) {{ totalCount libraries {{ items {{ titleRef }} }} }} }}"
        ), authenticated_actor.clone())).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json()?;
        assert_eq!(data["playerSearch"]["totalCount"], count);
        assert_eq!(data["playerSearch"]["libraries"].as_array().unwrap().len(), rows);
        if rows > 0 { assert_eq!(data["playerSearch"]["libraries"][0]["items"][0]["titleRef"], item_ref); }
    }
    let other = schema.execute(request_with_actor(
        "query { playerSearch(query: \"\", favoritesOnly: true) { totalCount } }", app.system_actor()
    )).await;
    assert!(other.errors.is_empty(), "{:?}", other.errors);
    assert_eq!(other.data.into_json()?["playerSearch"]["totalCount"], 0);
    let user_item_event_response = tokio::time::timeout(Duration::from_secs(2), user_item_next)
        .await??
        .expect("typed favorite user item data event response");
    assert!(user_item_event_response.errors.is_empty());
    let user_item_event_json = user_item_event_response.data.into_json()?;
    assert!(
        user_item_event_json["userItemDataEvents"]["sequence"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let user_item_event = &user_item_event_json["userItemDataEvents"]["itemData"];
    assert_eq!(user_item_event["itemRef"], item_ref);
    assert_eq!(user_item_event["itemKind"], "MOVIE");
    assert_eq!(user_item_event["itemId"], movie_id);
    assert_eq!(user_item_event["isFavorite"], true);
    assert!(user_item_event["personalRating"].is_null());
    assert_eq!(user_item_event["played"], false);
    assert_eq!(user_item_event["playCount"], 0);
    assert!(user_item_event["lastPlayedAtMs"].is_null());
    assert!(user_item_event["updatedAtMs"].as_u64().unwrap_or_default() > 0);
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("favorite user item data event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], USER_ITEM_DATA_UPDATED_TOPIC);
    let event_payload: UserItemDataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.item_ref, item_ref);
    assert_eq!(event_payload.item_kind, "movie");
    assert!(event_payload.is_favorite);
    assert_eq!(event_payload.personal_rating, None);
    assert!(!event_payload.played);
    let durable_event_payload = latest_user_item_data_event_payload(&app)?;
    assert_eq!(durable_event_payload.item_ref, item_ref);
    assert_eq!(durable_event_payload.item_kind, "movie");
    assert!(durable_event_payload.is_favorite);
    assert_eq!(durable_event_payload.personal_rating, None);
    assert!(!durable_event_payload.played);
    assert_eq!(durable_event_payload.play_count, 0);

    let playable_favorite_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                mutation {{
                  setUserItemFavoriteForPlayable(input: {{ playableRef: "{playable_ref}", isFavorite: true }}) {{
                    itemRef
                    itemKind
                    itemId
                    isFavorite
                    played
                    playCount
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(playable_favorite_response.errors.is_empty());
    let playable_favorite_json = playable_favorite_response.data.into_json()?;
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["itemRef"],
        item_ref
    );
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["itemKind"],
        "MOVIE"
    );
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["itemId"],
        movie_id
    );
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["isFavorite"],
        true
    );
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["played"],
        false
    );
    assert_eq!(
        playable_favorite_json["setUserItemFavoriteForPlayable"]["playCount"],
        0
    );

    let mut playable_user_item_stream =
        Box::pin(schema.clone().execute_stream(request_with_actor(
            &format!(
                r#"
                subscription {{
                  userItemDataEvents(filter: {{ playableRef: "{playable_ref}" }}) {{
                    sequence
                    occurredAtMs
                    itemData {{
                      itemRef
                      itemKind
                      itemId
                      isFavorite
                      personalRating
                      played
                      playCount
                      primaryArtwork {{
                        itemKind
                        itemId
                        imageType
                        status
                        source
                        url
                      }}
                    }}
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        )));
    let playable_user_item_next =
        tokio::spawn(async move { playable_user_item_stream.next().await });
    tokio::task::yield_now().await;

    let playable_rating_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                mutation {{
                  setUserItemRatingForPlayable(input: {{ playableRef: "{playable_ref}", personalRating: 7.25 }}) {{
                    itemRef
                    itemKind
                    itemId
                    isFavorite
                    personalRating
                    played
                    playCount
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(playable_rating_response.errors.is_empty());
    let playable_rating_json = playable_rating_response.data.into_json()?;
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["itemRef"],
        item_ref
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["itemKind"],
        "MOVIE"
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["itemId"],
        movie_id
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["isFavorite"],
        true
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["personalRating"].as_f64(),
        Some(7.25)
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["played"],
        false
    );
    assert_eq!(
        playable_rating_json["setUserItemRatingForPlayable"]["playCount"],
        0
    );
    let playable_user_item_event_response =
        tokio::time::timeout(Duration::from_secs(2), playable_user_item_next)
            .await??
            .expect("playable-filtered user item data event response");
    assert!(playable_user_item_event_response.errors.is_empty());
    let playable_user_item_event_json = playable_user_item_event_response.data.into_json()?;
    assert!(
        playable_user_item_event_json["userItemDataEvents"]["sequence"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let playable_user_item_event = &playable_user_item_event_json["userItemDataEvents"]["itemData"];
    assert_eq!(playable_user_item_event["itemRef"], item_ref);
    assert_eq!(playable_user_item_event["itemKind"], "MOVIE");
    assert_eq!(playable_user_item_event["itemId"], movie_id);
    assert_eq!(playable_user_item_event["isFavorite"], true);
    assert_eq!(
        playable_user_item_event["personalRating"].as_f64(),
        Some(7.25)
    );
    assert_eq!(playable_user_item_event["played"], false);
    assert_eq!(playable_user_item_event["playCount"], 0);
    let playable_event_artwork = &playable_user_item_event["primaryArtwork"];
    assert_eq!(playable_event_artwork["itemKind"], "MOVIE");
    assert_eq!(playable_event_artwork["itemId"], movie_id);
    assert_eq!(playable_event_artwork["imageType"], "primary");
    assert_eq!(playable_event_artwork["status"], "MISSING");
    assert!(playable_event_artwork["source"].is_null());
    assert!(playable_event_artwork["url"].is_null());

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut all_user_item_stream = Box::pin(schema.clone().execute_stream(request_with_actor(
        r#"
        subscription {
          userItemDataEvents {
            sequence
            occurredAtMs
            itemData {
              itemRef
              itemKind
              itemId
              isFavorite
              personalRating
              played
              playCount
            }
          }
        }
        "#,
        authenticated_actor.clone(),
    )));
    let all_user_item_next = tokio::spawn(async move { all_user_item_stream.next().await });
    tokio::task::yield_now().await;

    let rating_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                mutation {{
                  setUserItemRating(input: {{ itemRef: "{item_ref}", personalRating: 8.5 }}) {{
                    itemRef
                    isFavorite
                    personalRating
                    played
                    playCount
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(rating_response.errors.is_empty());
    let rating_json = rating_response.data.into_json()?;
    assert_eq!(rating_json["setUserItemRating"]["itemRef"], item_ref);
    assert_eq!(rating_json["setUserItemRating"]["isFavorite"], true);
    assert_eq!(
        rating_json["setUserItemRating"]["personalRating"].as_f64(),
        Some(8.5)
    );
    assert_eq!(rating_json["setUserItemRating"]["played"], false);
    assert_eq!(rating_json["setUserItemRating"]["playCount"], 0);
    let all_user_item_event_response =
        tokio::time::timeout(Duration::from_secs(2), all_user_item_next)
            .await??
            .expect("broad user item data event response");
    assert!(all_user_item_event_response.errors.is_empty());
    let all_user_item_event_json = all_user_item_event_response.data.into_json()?;
    assert!(
        all_user_item_event_json["userItemDataEvents"]["sequence"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let all_user_item_event = &all_user_item_event_json["userItemDataEvents"]["itemData"];
    assert_eq!(all_user_item_event["itemRef"], item_ref);
    assert_eq!(all_user_item_event["itemKind"], "MOVIE");
    assert_eq!(all_user_item_event["itemId"], movie_id);
    assert_eq!(all_user_item_event["isFavorite"], true);
    assert_eq!(all_user_item_event["personalRating"].as_f64(), Some(8.5));
    assert_eq!(all_user_item_event["played"], false);
    assert_eq!(all_user_item_event["playCount"], 0);
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("rating user item data event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], USER_ITEM_DATA_UPDATED_TOPIC);
    let event_payload: UserItemDataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.item_ref, item_ref);
    assert_eq!(event_payload.personal_rating, Some(8.5));
    assert!(event_payload.is_favorite);
    assert!(!event_payload.played);
    let durable_event_payload = latest_user_item_data_event_payload(&app)?;
    assert_eq!(durable_event_payload.item_ref, item_ref);
    assert_eq!(durable_event_payload.personal_rating, Some(8.5));
    assert!(durable_event_payload.is_favorite);
    assert!(!durable_event_payload.played);

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut filtered_user_item_stream =
        Box::pin(schema.clone().execute_stream(request_with_actor(
            &format!(
                r#"
                subscription {{
                  userItemDataEvents(filter: {{ itemRef: "{item_ref}" }}) {{
                    sequence
                    occurredAtMs
                    itemData {{
                      itemRef
                      itemKind
                      itemId
                      isFavorite
                      personalRating
                      played
                      playCount
                      lastPlayedAtMs
                    }}
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        )));
    let filtered_user_item_next =
        tokio::spawn(async move { filtered_user_item_stream.next().await });
    tokio::task::yield_now().await;

    let requested_last_played_at_ms = 1_725_000_000_123_u64;
    let played_json = execute_client_operation(
        &schema,
        &authenticated_actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "SetUserItemPlayed",
        serde_json::json!({
            "input": {
                "itemRef": item_ref.clone(),
                "played": true,
                "lastPlayedAtMs": requested_last_played_at_ms
            }
        }),
    )
    .await?;
    assert_eq!(played_json["setUserItemPlayed"]["itemRef"], item_ref);
    assert_eq!(played_json["setUserItemPlayed"]["isFavorite"], true);
    assert_eq!(played_json["setUserItemPlayed"]["played"], true);
    assert_eq!(played_json["setUserItemPlayed"]["playCount"], 1);
    assert_eq!(
        played_json["setUserItemPlayed"]["lastPlayedAtMs"].as_u64(),
        Some(requested_last_played_at_ms)
    );
    let filtered_user_item_event_response =
        tokio::time::timeout(Duration::from_secs(2), filtered_user_item_next)
            .await??
            .expect("filtered user item data event response");
    assert!(filtered_user_item_event_response.errors.is_empty());
    let filtered_user_item_event_json = filtered_user_item_event_response.data.into_json()?;
    assert!(
        filtered_user_item_event_json["userItemDataEvents"]["sequence"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let filtered_user_item_event = &filtered_user_item_event_json["userItemDataEvents"]["itemData"];
    assert_eq!(filtered_user_item_event["itemRef"], item_ref);
    assert_eq!(filtered_user_item_event["itemKind"], "MOVIE");
    assert_eq!(filtered_user_item_event["itemId"], movie_id);
    assert_eq!(filtered_user_item_event["isFavorite"], true);
    assert_eq!(
        filtered_user_item_event["personalRating"].as_f64(),
        Some(8.5)
    );
    assert_eq!(filtered_user_item_event["played"], true);
    assert_eq!(filtered_user_item_event["playCount"], 1);
    assert_eq!(
        filtered_user_item_event["lastPlayedAtMs"].as_u64(),
        Some(requested_last_played_at_ms)
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("played user item data event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], USER_ITEM_DATA_UPDATED_TOPIC);
    let event_payload: UserItemDataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.item_ref, item_ref);
    assert_eq!(event_payload.personal_rating, Some(8.5));
    assert!(event_payload.played);
    assert_eq!(event_payload.play_count, 1);
    assert_eq!(
        event_payload.last_played_at_ms,
        Some(requested_last_played_at_ms)
    );
    let durable_event_payload = latest_user_item_data_event_payload(&app)?;
    assert_eq!(durable_event_payload.item_ref, item_ref);
    assert_eq!(durable_event_payload.personal_rating, Some(8.5));
    assert!(durable_event_payload.played);
    assert_eq!(durable_event_payload.play_count, 1);
    assert_eq!(
        durable_event_payload.last_played_at_ms,
        Some(requested_last_played_at_ms)
    );

    let embedded_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                query {{
                  playerHome {{
                    recentRails {{
                      items {{
                        title
                        userData {{
                          itemRef
                          itemKind
                          itemId
                          isFavorite
                          personalRating
                          played
                          playCount
                          lastPlayedAtMs
                        }}
                      }}
                    }}
                  }}
                  playableForWatch(playableRef: "{item_ref}") {{
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                      contentType
                      contentLengthBytes
                    }}
                    userData {{
                      itemRef
                      itemKind
                      itemId
                      isFavorite
                      personalRating
                      played
                      playCount
                      lastPlayedAtMs
                    }}
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(
        embedded_response.errors.is_empty(),
        "{:?}",
        embedded_response.errors
    );
    let embedded_json = embedded_response.data.into_json()?;
    let home_user_data = &embedded_json["playerHome"]["recentRails"][0]["items"][0]["userData"];
    assert_eq!(home_user_data["itemRef"], item_ref);
    assert_eq!(home_user_data["itemKind"], "MOVIE");
    assert_eq!(home_user_data["itemId"], movie_id);
    assert_eq!(home_user_data["isFavorite"], true);
    assert_eq!(home_user_data["personalRating"].as_f64(), Some(8.5));
    assert_eq!(home_user_data["played"], true);
    assert_eq!(home_user_data["playCount"], 1);
    assert!(
        home_user_data["lastPlayedAtMs"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    assert_eq!(
        embedded_json["playableForWatch"]["userData"]["itemRef"],
        item_ref
    );
    assert_eq!(
        embedded_json["playableForWatch"]["userData"]["itemKind"],
        "MOVIE"
    );
    assert_eq!(
        embedded_json["playableForWatch"]["userData"]["itemId"],
        movie_id
    );
    assert_eq!(
        embedded_json["playableForWatch"]["userData"]["played"],
        true
    );
    let playable_artwork = &embedded_json["playableForWatch"]["primaryArtwork"];
    assert_eq!(playable_artwork["itemKind"], "MOVIE");
    assert_eq!(playable_artwork["itemId"], movie_id);
    assert_eq!(playable_artwork["imageType"], "primary");
    assert_eq!(playable_artwork["status"], "MISSING");
    assert!(playable_artwork["source"].is_null());
    assert!(playable_artwork["url"].is_null());
    assert!(playable_artwork["contentType"].is_null());
    assert!(playable_artwork["contentLengthBytes"].is_null());

    let unplayed_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                mutation {{
                  setUserItemPlayedForPlayable(input: {{ playableRef: "{playable_ref}", played: false }}) {{
                    isFavorite
                    personalRating
                    played
                    playCount
                    lastPlayedAtMs
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(unplayed_response.errors.is_empty());
    let unplayed_json = unplayed_response.data.into_json()?;
    assert_eq!(
        unplayed_json["setUserItemPlayedForPlayable"]["isFavorite"],
        true
    );
    assert_eq!(
        unplayed_json["setUserItemPlayedForPlayable"]["personalRating"].as_f64(),
        Some(8.5)
    );
    assert_eq!(
        unplayed_json["setUserItemPlayedForPlayable"]["played"],
        false
    );
    assert_eq!(
        unplayed_json["setUserItemPlayedForPlayable"]["playCount"],
        0
    );
    assert!(unplayed_json["setUserItemPlayedForPlayable"]["lastPlayedAtMs"].is_null());

    let client_favorite_json = execute_client_operation(
        &schema,
        &authenticated_actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "SetUserItemFavorite",
        serde_json::json!({
            "input": {
                "itemRef": item_ref.clone(),
                "isFavorite": false
            }
        }),
    )
    .await?;
    assert_eq!(
        client_favorite_json["setUserItemFavorite"]["itemRef"],
        item_ref
    );
    assert_eq!(
        client_favorite_json["setUserItemFavorite"]["isFavorite"],
        false
    );
    assert_eq!(client_favorite_json["setUserItemFavorite"]["played"], false);
    assert_eq!(client_favorite_json["setUserItemFavorite"]["playCount"], 0);

    let client_played_json = execute_client_operation(
        &schema,
        &authenticated_actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "SetUserItemPlayed",
        serde_json::json!({
            "input": {
                "itemRef": item_ref.clone(),
                "played": true
            }
        }),
    )
    .await?;
    assert_eq!(client_played_json["setUserItemPlayed"]["itemRef"], item_ref);
    assert_eq!(client_played_json["setUserItemPlayed"]["isFavorite"], false);
    assert_eq!(client_played_json["setUserItemPlayed"]["played"], true);
    assert_eq!(client_played_json["setUserItemPlayed"]["playCount"], 1);
    assert!(
        client_played_json["setUserItemPlayed"]["lastPlayedAtMs"]
            .as_u64()
            .is_some_and(|value| value > 0)
    );
    Ok(())
}

fn latest_user_item_data_event_payload(app: &App) -> Result<UserItemDataUpdated> {
    let event_log_entry = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 500)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == USER_ITEM_DATA_UPDATED_TOPIC)
        .context("user item data updated event log entry")?;

    Ok(serde_json::from_value(event_log_entry.payload)?)
}

#[tokio::test]
async fn series_queries_expose_resolved_episode_hierarchy() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_series",
        "library catalog series",
        |config, expected_engine| async move {
            series_queries_expose_resolved_episode_hierarchy_case(config, expected_engine).await
        },
    )
    .await
}

async fn series_queries_expose_resolved_episode_hierarchy_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "tv")?;
    create_media_file(
        &root_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode bytes",
    )?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    app.resolve_pending_library_metadata(&actor, 10)?;

    let response = schema
        .execute(admin_request(
            &app,
            r#"
            query {
              seriesList(page: { limit: 10, offset: 0 }) {
                totalCount
                nodes {
                  id
                  title
                }
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let series_id = json["seriesList"]["nodes"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    assert_eq!(json["seriesList"]["totalCount"], 1);
    assert_eq!(json["seriesList"]["nodes"][0]["title"], "Station Eleven");

    let detail_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  seriesDetail(id: "{series_id}") {{
                    title
                    seasons {{
                      id
                      title
                      episodes {{
                        id
                        title
                        episodeNumber
                      }}
                    }}
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(detail_response.errors.is_empty());
    let detail_json = detail_response.data.into_json()?;
    assert_eq!(detail_json["seriesDetail"]["title"], "Station Eleven");
    assert_eq!(
        detail_json["seriesDetail"]["seasons"][0]["title"],
        "Season 1"
    );
    assert_eq!(
        detail_json["seriesDetail"]["seasons"][0]["episodes"][0]["title"],
        "Hawk from a Handsaw"
    );
    assert_eq!(
        detail_json["seriesDetail"]["seasons"][0]["episodes"][0]["episodeNumber"],
        2
    );
    let season_id = detail_json["seriesDetail"]["seasons"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let episode_id = detail_json["seriesDetail"]["seasons"][0]["episodes"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    assert_client_query_executes(
        &schema,
        &actor,
        "client-core library",
        CLIENT_LIBRARY_GRAPHQL_SOURCE,
        "LoadSeriesList",
        serde_json::json!({ "page": null }),
    )
    .await?;
    assert_client_query_executes(
        &schema,
        &actor,
        "client-core library",
        CLIENT_LIBRARY_GRAPHQL_SOURCE,
        "LoadSeriesDetail",
        serde_json::json!({ "id": series_id }),
    )
    .await?;

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let update_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                mutation {{
                  updateSeriesMetadata(
                    seriesId: "{series_id}"
                    input: {{
                      title: "Station Eleven: Restored"
                      sortTitle: "Station Eleven Restored"
                      summary: "Edited through Volt GraphQL."
                      releaseYear: 2022
                      firstAiredOn: "2022-01-01"
                      imageUrl: "https://images.example.test/station-eleven.jpg"
                      externalRefs: [
                        {{ namespace: "tvdb", value: "371884" }}
                        {{ namespace: "imdb", value: "tt10574236" }}
                      ]
                    }}
                  ) {{
                    title
                    sortTitle
                    summary
                    year
                    firstAiredOn
                    posterUrl
                    externalRefs {{
                      namespace
                      value
                    }}
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(update_response.errors.is_empty());
    let update_json = update_response.data.into_json()?;
    let updated_series = &update_json["updateSeriesMetadata"];
    assert_eq!(updated_series["title"], "Station Eleven: Restored");
    assert_eq!(updated_series["sortTitle"], "Station Eleven Restored");
    assert_eq!(updated_series["summary"], "Edited through Volt GraphQL.");
    assert_eq!(updated_series["year"], 2022);
    assert_eq!(updated_series["firstAiredOn"], "2022-01-01");
    assert_eq!(
        updated_series["posterUrl"],
        "https://images.example.test/station-eleven.jpg"
    );
    assert!(
        updated_series["externalRefs"]
            .as_array()
            .expect("updated series external refs")
            .iter()
            .any(|reference| reference["namespace"].as_str() == Some("imdb")
                && reference["value"].as_str() == Some("tt10574236"))
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("series metadata event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["events"]["topic"],
        volt_model::library::LIBRARY_SERIES_METADATA_UPDATED_TOPIC
    );
    let event_payload: SeriesMetadataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.series_id, series_id.parse::<SeriesId>()?);
    assert_eq!(event_payload.title, "Station Eleven: Restored");
    assert_eq!(event_payload.year, Some(2022));
    assert_eq!(event_payload.external_refs.len(), 2);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_SERIES_METADATA_UPDATED_TOPIC)
    );

    let native_series_update_json = execute_client_operation(
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "UpdateSeriesMetadata",
        serde_json::json!({
            "seriesId": series_id,
            "input": {
                "title": "Station Eleven: Native Cut",
                "sortTitle": "Station Eleven Native Cut",
                "summary": "Edited through the native client document.",
                "releaseYear": 2023,
                "firstAiredOn": "2023-01-01",
                "imageUrl": "https://images.example.test/station-eleven-native.jpg",
                "externalRefs": [
                    { "namespace": "tvdb", "value": "371884" }
                ]
            }
        }),
    )
    .await?;
    assert_eq!(
        native_series_update_json["updateSeriesMetadata"]["title"],
        "Station Eleven: Native Cut"
    );
    assert_eq!(
        native_series_update_json["updateSeriesMetadata"]["posterUrl"],
        "https://images.example.test/station-eleven-native.jpg"
    );

    let wasm_series_update_json = execute_client_operation(
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "UpdateSeriesMetadata",
        serde_json::json!({
            "seriesId": series_id,
            "input": {
                "title": "Station Eleven: WASM Cut",
                "sortTitle": "Station Eleven WASM Cut",
                "summary": "Edited through the WASM client document.",
                "releaseYear": 2024,
                "firstAiredOn": "2024-01-01",
                "imageUrl": "https://images.example.test/station-eleven-wasm.jpg",
                "externalRefs": [
                    { "namespace": "imdb", "value": "tt10574236" }
                ]
            }
        }),
    )
    .await?;
    assert_eq!(
        wasm_series_update_json["updateSeriesMetadata"]["title"],
        "Station Eleven: WASM Cut"
    );
    assert_eq!(
        wasm_series_update_json["updateSeriesMetadata"]["externalRefs"][0]["namespace"],
        "imdb"
    );

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let season_update_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                mutation {{
                  updateSeasonMetadata(
                    seasonId: "{season_id}"
                    input: {{
                      title: "Volume One"
                      seasonNumber: 1
                      externalRefs: [
                        {{ namespace: "tvdb-season", value: "1" }}
                      ]
                    }}
                  ) {{
                    id
                    title
                    seasonNumber
                    episodes {{
                      id
                      title
                    }}
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(season_update_response.errors.is_empty());
    let season_update_json = season_update_response.data.into_json()?;
    let updated_season = &season_update_json["updateSeasonMetadata"];
    assert_eq!(updated_season["id"], season_id);
    assert_eq!(updated_season["title"], "Volume One");
    assert_eq!(updated_season["seasonNumber"], 1);
    assert_eq!(updated_season["episodes"][0]["id"], episode_id);
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("season metadata event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["events"]["topic"],
        volt_model::library::LIBRARY_SEASON_METADATA_UPDATED_TOPIC
    );
    let event_payload: SeasonMetadataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.season_id, season_id.parse::<SeasonId>()?);
    assert_eq!(event_payload.title, "Volume One");
    assert_eq!(event_payload.season_number, 1);
    assert_eq!(event_payload.external_refs.len(), 1);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_SEASON_METADATA_UPDATED_TOPIC)
    );

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let episode_update_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                mutation {{
                  updateEpisodeMetadata(
                    episodeId: "{episode_id}"
                    input: {{
                      title: "Hawk from a Handsaw: Restored"
                      summary: "Edited episode through Volt GraphQL."
                      seasonNumber: 1
                      episodeNumber: 3
                      airedOn: "2022-01-02"
                      externalRefs: [
                        {{ namespace: "tvdb", value: "8240580" }}
                      ]
                    }}
                  ) {{
                    id
                    title
                    episodeNumber
                    summary
                    airedOn
                    externalRefs {{
                      namespace
                      value
                    }}
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(episode_update_response.errors.is_empty());
    let episode_update_json = episode_update_response.data.into_json()?;
    let updated_episode = &episode_update_json["updateEpisodeMetadata"];
    assert_eq!(updated_episode["id"], episode_id);
    assert_eq!(updated_episode["title"], "Hawk from a Handsaw: Restored");
    assert_eq!(updated_episode["episodeNumber"], 3);
    assert_eq!(
        updated_episode["summary"],
        "Edited episode through Volt GraphQL."
    );
    assert_eq!(updated_episode["airedOn"], "2022-01-02");
    assert_eq!(updated_episode["externalRefs"][0]["namespace"], "tvdb");
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("episode metadata event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["events"]["topic"],
        volt_model::library::LIBRARY_EPISODE_METADATA_UPDATED_TOPIC
    );
    let event_payload: EpisodeMetadataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.episode_id, episode_id.parse::<EpisodeId>()?);
    assert_eq!(event_payload.title, "Hawk from a Handsaw: Restored");
    assert_eq!(event_payload.episode_number, 3);
    assert_eq!(
        event_payload.summary.as_deref(),
        Some("Edited episode through Volt GraphQL.")
    );
    assert_eq!(event_payload.external_refs.len(), 1);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_EPISODE_METADATA_UPDATED_TOPIC)
    );
    Ok(())
}

#[tokio::test]
async fn movie_query_exposes_enriched_metadata_refs_and_provenance() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_movie_metadata",
        "library catalog movie metadata",
        |config, expected_engine| async move {
            movie_query_exposes_enriched_metadata_refs_and_provenance_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn movie_query_exposes_enriched_metadata_refs_and_provenance_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();
    let root_path = create_library_path(&base, "movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"movie bytes")?;

    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    let movie = repository
        .resolve_movie_candidate(candidate.id, &smg_movie_metadata("Arrival", Some(2016)))?;
    let authenticated_actor = authenticated_actor(&app)?;

    let response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                query {{
                  movie(id: "{movie_id}") {{
                    title
                    sortTitle
                    summary
                    releaseYear
                    posterUrl
                    runtimeMs
                    status
                    studio
                    language
                    metadataEnrichmentState
                    metadataProvider
                    metadataEnrichedAtMs
                    externalRefs {{
                      namespace
                      value
                    }}
                  }}
                  playableForWatch(playableRef: "movie:{movie_id}") {{
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                      contentType
                      contentLengthBytes
                    }}
                  }}
                  libraryCard: playerLibrary(slug: "movies") {{
                    items {{
                      title
                      primaryArtwork {{
                        itemKind
                        itemId
                        imageType
                        status
                        source
                        url
                        contentType
                        contentLengthBytes
                      }}
                    }}
                  }}
                  titleDetail: playerTitle(librarySlug: "movies", titleSlug: "arrival") {{
                    primaryArtwork {{
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                      contentType
                      contentLengthBytes
                    }}
                  }}
                }}
                "#,
                movie_id = movie.id,
            ),
            authenticated_actor,
        ))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    let movie_json = &json["movie"];
    assert_eq!(movie_json["title"], "Arrival");
    assert_eq!(movie_json["sortTitle"], "Arrival, The");
    assert_eq!(movie_json["summary"], "An enriched movie summary.");
    assert_eq!(movie_json["releaseYear"], 2016);
    assert_eq!(
        movie_json["posterUrl"],
        "https://images.example.test/poster.jpg"
    );
    let playable_artwork = &json["playableForWatch"]["primaryArtwork"];
    assert_eq!(playable_artwork["itemKind"], "MOVIE");
    assert_eq!(playable_artwork["itemId"], movie.id.to_string());
    assert_eq!(playable_artwork["imageType"], "primary");
    assert_eq!(playable_artwork["status"], "AVAILABLE");
    assert_eq!(playable_artwork["source"], "REMOTE");
    assert_eq!(
        playable_artwork["url"],
        "https://images.example.test/poster.jpg"
    );
    assert!(playable_artwork["contentType"].is_null());
    assert!(playable_artwork["contentLengthBytes"].is_null());
    let card_artwork = &json["libraryCard"]["items"][0]["primaryArtwork"];
    assert_eq!(json["libraryCard"]["items"][0]["title"], "Arrival");
    assert_eq!(card_artwork["itemKind"], "MOVIE");
    assert_eq!(card_artwork["itemId"], movie.id.to_string());
    assert_eq!(card_artwork["imageType"], "primary");
    assert_eq!(card_artwork["status"], "AVAILABLE");
    assert_eq!(card_artwork["source"], "REMOTE");
    assert_eq!(
        card_artwork["url"],
        "https://images.example.test/poster.jpg"
    );
    assert!(card_artwork["contentType"].is_null());
    assert!(card_artwork["contentLengthBytes"].is_null());
    let title_artwork = &json["titleDetail"]["primaryArtwork"];
    assert_eq!(title_artwork["itemKind"], "MOVIE");
    assert_eq!(title_artwork["itemId"], movie.id.to_string());
    assert_eq!(title_artwork["imageType"], "primary");
    assert_eq!(title_artwork["status"], "AVAILABLE");
    assert_eq!(title_artwork["source"], "REMOTE");
    assert_eq!(
        title_artwork["url"],
        "https://images.example.test/poster.jpg"
    );
    assert!(title_artwork["contentType"].is_null());
    assert!(title_artwork["contentLengthBytes"].is_null());
    assert_eq!(movie_json["runtimeMs"], 6_900_000);
    assert_eq!(movie_json["status"], "released");
    assert_eq!(movie_json["studio"], "Paramount");
    assert_eq!(movie_json["language"], "eng");
    assert_eq!(movie_json["metadataEnrichmentState"], "SMG_ENRICHED");
    assert_eq!(movie_json["metadataProvider"], "smg");
    assert_eq!(movie_json["metadataEnrichedAtMs"], 1_700_000_000_000_u64);
    let refs = movie_json["externalRefs"]
        .as_array()
        .expect("external refs");
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0]["namespace"], "imdb");
    assert_eq!(refs[0]["value"], "tt2543164");
    assert_eq!(refs[1]["namespace"], "tvdb");
    assert_eq!(refs[1]["value"], "123");

    let mut stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let root_id = root.id.to_string();
    let mut library_stream = Box::pin(schema.clone().execute_stream(admin_request(
        &app,
        &format!(
            r#"
            subscription {{
              libraryEvents(filter: {{ rootId: "{root_id}" }}) {{
                sequence
                occurredAtMs
                eventKind
                rootId
                metadata {{
                  itemKind
                  itemId
                  libraryRootId
                  title
                  sortTitle
                  summary
                  releaseYear
                  metadataComplete
                  genres
                  externalRefs {{
                    namespace
                    value
                  }}
                }}
              }}
            }}
            "#
        ),
    )));
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let update_response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                mutation {{
                  updateMovieMetadata(
                    movieId: "{movie_id}"
                    input: {{
                      title: "Arrival: Director's Cut"
                      sortTitle: "Arrival Directors Cut"
                      summary: "Edited through Volt GraphQL."
                      releaseYear: 2017
                      genres: ["Science Fiction", "Drama"]
                      externalRefs: [
                        {{ namespace: "imdb", value: "tt2543164" }}
                        {{ namespace: "tmdb", value: "329865" }}
                      ]
                    }}
                  ) {{
                    title
                    sortTitle
                    summary
                    releaseYear
                    externalRefs {{
                      namespace
                      value
                    }}
                  }}
                }}
                "#,
                movie_id = movie.id,
            ),
        ))
        .await;

    assert!(update_response.errors.is_empty());
    let update_json = update_response.data.into_json()?;
    let updated_movie = &update_json["updateMovieMetadata"];
    assert_eq!(updated_movie["title"], "Arrival: Director's Cut");
    assert_eq!(updated_movie["sortTitle"], "Arrival Directors Cut");
    assert_eq!(updated_movie["summary"], "Edited through Volt GraphQL.");
    assert_eq!(updated_movie["releaseYear"], 2017);
    assert_eq!(
        updated_movie["externalRefs"][1]["namespace"].as_str(),
        Some("tmdb")
    );
    assert_eq!(
        updated_movie["externalRefs"][1]["value"].as_str(),
        Some("329865")
    );
    let library_event_response =
        tokio::time::timeout(Duration::from_secs(2), library_next_response)
            .await??
            .expect("typed movie metadata event response");
    assert!(library_event_response.errors.is_empty());
    let library_event_json = library_event_response.data.into_json()?;
    let library_event = &library_event_json["libraryEvents"];
    assert_eq!(library_event["eventKind"], "MOVIE_METADATA_UPDATED");
    assert_eq!(library_event["rootId"], root_id);
    assert!(library_event["metadata"]["itemId"].is_string());
    assert_eq!(library_event["metadata"]["itemKind"], "MOVIE");
    assert_eq!(library_event["metadata"]["libraryRootId"], root_id);
    assert_eq!(
        library_event["metadata"]["title"],
        "Arrival: Director's Cut"
    );
    assert_eq!(
        library_event["metadata"]["sortTitle"],
        "Arrival Directors Cut"
    );
    assert_eq!(
        library_event["metadata"]["summary"],
        "Edited through Volt GraphQL."
    );
    assert_eq!(library_event["metadata"]["releaseYear"], 2017);
    assert_eq!(library_event["metadata"]["metadataComplete"], true);
    assert_eq!(library_event["metadata"]["genres"][0], "Science Fiction");
    assert_eq!(
        library_event["metadata"]["externalRefs"][1]["namespace"],
        "tmdb"
    );

    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .expect("movie metadata event response");
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["events"]["topic"],
        volt_model::library::LIBRARY_MOVIE_METADATA_UPDATED_TOPIC
    );
    let event_payload: MovieMetadataUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.movie_id, movie.id);
    assert_eq!(event_payload.title, "Arrival: Director's Cut");
    assert_eq!(event_payload.release_year, Some(2017));
    assert_eq!(event_payload.external_refs.len(), 2);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(volt_model::library::LIBRARY_MOVIE_METADATA_UPDATED_TOPIC)
    );

    let native_update_json = execute_client_operation(
        &schema,
        &actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        "UpdateMovieMetadata",
        serde_json::json!({
            "movieId": movie.id.to_string(),
            "input": {
                "title": "Arrival: Native Cut",
                "sortTitle": "Arrival Native Cut",
                "summary": "Edited through the native client document.",
                "releaseYear": 2018,
                "genres": ["Science Fiction"],
                "externalRefs": [
                    { "namespace": "imdb", "value": "tt2543164" }
                ]
            }
        }),
    )
    .await?;
    assert_eq!(
        native_update_json["updateMovieMetadata"]["title"],
        "Arrival: Native Cut"
    );
    assert_eq!(
        native_update_json["updateMovieMetadata"]["metadataComplete"],
        true
    );

    let wasm_update_json = execute_client_operation(
        &schema,
        &actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        "UpdateMovieMetadata",
        serde_json::json!({
            "movieId": movie.id.to_string(),
            "input": {
                "title": "Arrival: WASM Cut",
                "sortTitle": "Arrival WASM Cut",
                "summary": "Edited through the WASM client document.",
                "releaseYear": 2019,
                "genres": ["Drama"],
                "externalRefs": [
                    { "namespace": "tmdb", "value": "329865" }
                ]
            }
        }),
    )
    .await?;
    assert_eq!(
        wasm_update_json["updateMovieMetadata"]["title"],
        "Arrival: WASM Cut"
    );
    assert_eq!(
        wasm_update_json["updateMovieMetadata"]["externalRefs"][0]["namespace"],
        "tmdb"
    );
    Ok(())
}

#[tokio::test]
async fn player_queries_expose_library_home_title_and_season_surfaces() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_player",
        "library catalog player surfaces",
        |config, expected_engine| async move {
            player_queries_expose_library_home_title_and_season_surfaces_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn player_queries_expose_library_home_title_and_season_surfaces_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let actor = app.system_actor();

    let movie_root_path = create_library_path(&base, "movies")?;
    create_media_file(&movie_root_path, "Arrival (2016).mp4", b"movie bytes")?;
    let movie_root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Films".to_string(),
            path: movie_root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, movie_root.id)?;

    let tv_root_path = create_library_path(&base, "tv")?;
    create_media_file(
        &tv_root_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode bytes",
    )?;
    create_media_file(
        &tv_root_path,
        "Station Eleven/Season 01/S01E03 - Hurricane.mkv",
        b"episode bytes",
    )?;
    let tv_root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Shows".to_string(),
            path: tv_root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, tv_root.id)?;

    let repository = store_library_repository(&app)?;
    for candidate in app.library_ingest_candidates(&actor, None)? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let authenticated_actor = authenticated_actor(&app)?;

    let overview_response = schema
        .execute(request_with_actor(
            r#"
            query {
              playerLibraries {
                name
                slug
                kind
              }
              playerHome {
                libraries {
                  name
                  slug
                }
                continueWatching {
                  playableRef
                  posterUrl
                }
                nextUp {
                  playableTitle
                  posterUrl
                }
                recentRails {
                  library {
                    name
                    slug
                  }
                  items {
                    title
                    titleId
                    titleSlug
                    kind
                    playableRef
                    runtimeMs
                    bookmark {
                      positionMs
                      runtimeMs
                      resumable
                    }
                    resumeEntry {
                      playableRef
                      playableTitle
                    }
                    nextUpEntry {
                      playableRef
                      playableTitle
                    }
                    posterUrl
                    primaryArtwork {
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                      contentType
                      contentLengthBytes
                    }
                  }
                }
              }
              films: playerLibrary(slug: "films") {
                library {
                  name
                  slug
                }
                totalCount
                items {
                  title
                  titleId
                  titleSlug
                  kind
                  playableRef
                  runtimeMs
                  bookmark {
                    positionMs
                    runtimeMs
                    resumable
                  }
                  resumeEntry {
                    playableRef
                    playableTitle
                  }
                  nextUpEntry {
                    playableRef
                    playableTitle
                  }
                  posterUrl
                  primaryArtwork {
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }
                }
              }
              shows: playerLibrary(slug: "shows") {
                library {
                  name
                  slug
                }
                totalCount
                items {
                  title
                  titleId
                  titleSlug
                  kind
                  playableRef
                  runtimeMs
                  bookmark {
                    positionMs
                    runtimeMs
                    resumable
                  }
                  resumeEntry {
                    playableRef
                    playableTitle
                  }
                  nextUpEntry {
                    playableRef
                    playableTitle
                  }
                  posterUrl
                  primaryArtwork {
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }
                }
              }
              search: playerSearch(query: "station") {
                query
                totalCount
                libraries {
                  library {
                    slug
                  }
                  totalCount
                  items {
                    title
                    titleId
                    titleSlug
                    kind
                    playableRef
                    runtimeMs
                    bookmark {
                      positionMs
                      runtimeMs
                      resumable
                    }
                    resumeEntry {
                      playableRef
                      playableTitle
                    }
                    nextUpEntry {
                      playableRef
                      playableTitle
                    }
                    posterUrl
                    primaryArtwork {
                      itemKind
                      itemId
                      imageType
                      status
                      source
                      url
                      contentType
                      contentLengthBytes
                    }
                  }
                }
              }
            }
            "#,
            authenticated_actor.clone(),
        ))
        .await;

    assert!(
        overview_response.errors.is_empty(),
        "{:?}",
        overview_response.errors
    );
    let overview_json = overview_response.data.into_json()?;
    assert_eq!(overview_json["playerLibraries"][0]["slug"], "films");
    assert_eq!(overview_json["playerLibraries"][1]["slug"], "shows");
    assert_eq!(overview_json["playerHome"]["libraries"][0]["slug"], "films");
    assert_eq!(overview_json["playerHome"]["libraries"][1]["slug"], "shows");
    assert_eq!(
        overview_json["playerHome"]["continueWatching"]
            .as_array()
            .expect("continue-watching array")
            .len(),
        0
    );
    assert_eq!(
        overview_json["playerHome"]["nextUp"]
            .as_array()
            .expect("next-up array")
            .len(),
        0
    );
    assert_eq!(overview_json["films"]["totalCount"], 1);
    assert_eq!(overview_json["films"]["items"][0]["title"], "Arrival");
    let film_title_id = overview_json["films"]["items"][0]["titleId"]
        .as_str()
        .context("film title id")?;
    assert_eq!(overview_json["films"]["items"][0]["titleSlug"], "arrival");
    assert!(
        overview_json["films"]["items"][0]["playableRef"]
            .as_str()
            .is_some_and(|value| value.starts_with("movie:"))
    );
    assert_eq!(overview_json["films"]["items"][0]["runtimeMs"], 90_000);
    assert!(overview_json["films"]["items"][0]["bookmark"].is_null());
    assert!(overview_json["films"]["items"][0]["resumeEntry"].is_null());
    assert!(overview_json["films"]["items"][0]["nextUpEntry"].is_null());
    assert!(overview_json["films"]["items"][0]["posterUrl"].is_null());
    let film_artwork = &overview_json["films"]["items"][0]["primaryArtwork"];
    assert_eq!(film_artwork["itemKind"], "MOVIE");
    assert_eq!(film_artwork["itemId"], film_title_id);
    assert_eq!(film_artwork["imageType"], "primary");
    assert_eq!(film_artwork["status"], "MISSING");
    assert!(film_artwork["source"].is_null());
    assert!(film_artwork["url"].is_null());
    assert_eq!(overview_json["shows"]["totalCount"], 1);
    assert_eq!(
        overview_json["shows"]["items"][0]["title"],
        "Station Eleven"
    );
    let series_title_id = overview_json["shows"]["items"][0]["titleId"]
        .as_str()
        .context("series title id")?;
    assert_eq!(
        overview_json["shows"]["items"][0]["titleSlug"],
        "station-eleven"
    );
    assert!(overview_json["shows"]["items"][0]["playableRef"].is_null());
    assert!(overview_json["shows"]["items"][0]["runtimeMs"].is_null());
    assert!(overview_json["shows"]["items"][0]["bookmark"].is_null());
    assert!(overview_json["shows"]["items"][0]["resumeEntry"].is_null());
    assert_eq!(
        overview_json["shows"]["items"][0]["nextUpEntry"]["playableTitle"],
        "Hawk from a Handsaw"
    );
    assert!(overview_json["shows"]["items"][0]["posterUrl"].is_null());
    let show_artwork = &overview_json["shows"]["items"][0]["primaryArtwork"];
    assert_eq!(show_artwork["itemKind"], "SERIES");
    assert_eq!(show_artwork["itemId"], series_title_id);
    assert_eq!(show_artwork["imageType"], "primary");
    assert_eq!(show_artwork["status"], "MISSING");
    assert!(show_artwork["source"].is_null());
    assert!(show_artwork["url"].is_null());
    assert_eq!(overview_json["search"]["query"], "station");
    assert_eq!(overview_json["search"]["totalCount"], 1);
    assert_eq!(
        overview_json["search"]["libraries"][0]["library"]["slug"],
        "shows"
    );
    assert_eq!(overview_json["search"]["libraries"][0]["totalCount"], 1);
    assert_eq!(
        overview_json["search"]["libraries"][0]["items"][0]["title"],
        "Station Eleven"
    );
    assert_eq!(
        overview_json["search"]["libraries"][0]["items"][0]["titleId"],
        series_title_id
    );
    assert!(overview_json["search"]["libraries"][0]["items"][0]["playableRef"].is_null());
    assert!(overview_json["search"]["libraries"][0]["items"][0]["runtimeMs"].is_null());
    assert!(overview_json["search"]["libraries"][0]["items"][0]["bookmark"].is_null());
    assert!(overview_json["search"]["libraries"][0]["items"][0]["resumeEntry"].is_null());
    assert_eq!(
        overview_json["search"]["libraries"][0]["items"][0]["nextUpEntry"]["playableTitle"],
        "Hawk from a Handsaw"
    );
    assert!(overview_json["search"]["libraries"][0]["items"][0]["posterUrl"].is_null());
    let search_artwork = &overview_json["search"]["libraries"][0]["items"][0]["primaryArtwork"];
    assert_eq!(search_artwork["itemKind"], "SERIES");
    assert_eq!(search_artwork["itemId"], series_title_id);
    assert_eq!(search_artwork["imageType"], "primary");
    assert_eq!(search_artwork["status"], "MISSING");
    assert!(search_artwork["source"].is_null());
    assert!(search_artwork["url"].is_null());

    let detail_response = schema
        .execute(request_with_actor(
            r#"
            query {
              movieTitle: playerTitle(librarySlug: "films", titleSlug: "arrival") {
                title
                titleId
                kind
                posterUrl
                runtimeMs
                playableRef
                primaryArtwork {
                  itemKind
                  imageType
                  status
                  source
                  url
                }
                seasons {
                  seasonSlug
                }
              }
              seriesTitle: playerTitle(librarySlug: "shows", titleSlug: "station-eleven") {
                title
                titleId
                kind
                posterUrl
                runtimeMs
                playableRef
                primaryArtwork {
                  itemKind
                  imageType
                  status
                  source
                  url
                }
                seasons {
                  seasonSlug
                  title
                }
                resumeEntry {
                  playableRef
                }
                nextUpEntry {
                  itemKind
                  itemId
                  playableTitle
                  posterUrl
                }
              }
              season: playerSeason(
                librarySlug: "shows"
                titleSlug: "station-eleven"
                seasonSlug: "season-1"
              ) {
                seasonTitle
                titleId
                seasonSlug
                posterUrl
                primaryArtwork {
                  itemKind
                  imageType
                  status
                  source
                  url
                }
                nextUpEntry {
                  itemKind
                  itemId
                  playableTitle
                  posterUrl
                }
                episodes {
                  episodeId
                  title
                  episodeNumber
                  playableRef
                  primaryArtwork {
                    itemKind
                    imageType
                    status
                    source
                    url
                  }
                }
              }
            }
            "#,
            authenticated_actor.clone(),
        ))
        .await;

    assert!(
        detail_response.errors.is_empty(),
        "{:?}",
        detail_response.errors
    );
    let detail_json = detail_response.data.into_json()?;
    assert_eq!(detail_json["movieTitle"]["title"], "Arrival");
    assert_eq!(detail_json["movieTitle"]["titleId"], film_title_id);
    assert_eq!(detail_json["movieTitle"]["kind"], "MOVIE");
    assert!(detail_json["movieTitle"]["posterUrl"].is_null());
    assert_eq!(detail_json["movieTitle"]["runtimeMs"], 90_000);
    let movie_title_artwork = &detail_json["movieTitle"]["primaryArtwork"];
    assert_eq!(movie_title_artwork["itemKind"], "MOVIE");
    assert_eq!(movie_title_artwork["imageType"], "primary");
    assert_eq!(movie_title_artwork["status"], "MISSING");
    assert!(movie_title_artwork["source"].is_null());
    assert!(movie_title_artwork["url"].is_null());
    assert!(
        detail_json["movieTitle"]["playableRef"]
            .as_str()
            .unwrap_or_default()
            .starts_with("movie:"),
    );
    assert_eq!(detail_json["seriesTitle"]["title"], "Station Eleven");
    assert_eq!(detail_json["seriesTitle"]["titleId"], series_title_id);
    assert_eq!(detail_json["seriesTitle"]["kind"], "SERIES");
    assert!(detail_json["seriesTitle"]["posterUrl"].is_null());
    assert!(detail_json["seriesTitle"]["runtimeMs"].is_null());
    assert!(detail_json["seriesTitle"]["playableRef"].is_null());
    let series_title_artwork = &detail_json["seriesTitle"]["primaryArtwork"];
    assert_eq!(series_title_artwork["itemKind"], "SERIES");
    assert_eq!(series_title_artwork["imageType"], "primary");
    assert_eq!(series_title_artwork["status"], "MISSING");
    assert!(series_title_artwork["source"].is_null());
    assert!(series_title_artwork["url"].is_null());
    assert_eq!(
        detail_json["seriesTitle"]["seasons"][0]["seasonSlug"],
        "season-1"
    );
    assert_eq!(
        detail_json["seriesTitle"]["nextUpEntry"]["playableTitle"],
        "Hawk from a Handsaw"
    );
    assert_eq!(
        detail_json["seriesTitle"]["nextUpEntry"]["itemKind"],
        "EPISODE"
    );
    assert!(detail_json["seriesTitle"]["nextUpEntry"]["posterUrl"].is_null());
    assert_eq!(detail_json["season"]["seasonTitle"], "Season 1");
    assert_eq!(detail_json["season"]["titleId"], series_title_id);
    assert!(detail_json["season"]["posterUrl"].is_null());
    let season_artwork = &detail_json["season"]["primaryArtwork"];
    assert_eq!(season_artwork["itemKind"], "SERIES");
    assert_eq!(season_artwork["imageType"], "primary");
    assert_eq!(season_artwork["status"], "MISSING");
    assert!(season_artwork["source"].is_null());
    assert!(season_artwork["url"].is_null());
    assert_eq!(
        detail_json["season"]["nextUpEntry"]["playableTitle"],
        "Hawk from a Handsaw"
    );
    assert_eq!(detail_json["season"]["nextUpEntry"]["itemKind"], "EPISODE");
    assert!(detail_json["season"]["nextUpEntry"]["posterUrl"].is_null());
    assert_eq!(
        detail_json["season"]["episodes"][0]["title"],
        "Hawk from a Handsaw"
    );
    assert_eq!(detail_json["season"]["episodes"][0]["episodeNumber"], 2);
    let episode_artwork = &detail_json["season"]["episodes"][0]["primaryArtwork"];
    assert_eq!(episode_artwork["itemKind"], "SERIES");
    assert_eq!(episode_artwork["imageType"], "primary");
    assert_eq!(episode_artwork["status"], "MISSING");
    assert!(episode_artwork["source"].is_null());
    assert!(episode_artwork["url"].is_null());
    assert_eq!(detail_json["season"]["episodes"][1]["title"], "Hurricane");
    assert_eq!(detail_json["season"]["episodes"][1]["episodeNumber"], 3);
    let first_episode_id = detail_json["season"]["episodes"][0]["episodeId"]
        .as_str()
        .context("first episode id")?;
    let second_episode_id = detail_json["season"]["episodes"][1]["episodeId"]
        .as_str()
        .context("second episode id")?;
    assert_eq!(
        detail_json["seriesTitle"]["nextUpEntry"]["itemId"],
        first_episode_id
    );
    assert_eq!(
        detail_json["season"]["nextUpEntry"]["itemId"],
        first_episode_id
    );

    let episode_playable_ref = detail_json["season"]["episodes"][0]["playableRef"]
        .as_str()
        .unwrap_or_default();
    let episode_item_ref = format!("episode:{first_episode_id}");
    assert_player_client_queries_execute(
        &schema,
        &authenticated_actor,
        "native",
        NATIVE_CLIENT_SOURCE,
        episode_playable_ref,
        &episode_item_ref,
    )
    .await?;
    assert_player_client_queries_execute(
        &schema,
        &authenticated_actor,
        "wasm",
        WASM_CLIENT_SOURCE,
        episode_playable_ref,
        &episode_item_ref,
    )
    .await?;

    let playable_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                query {{
                  playableForWatch(playableRef: "{episode_playable_ref}") {{
                    itemKind
                    itemId
                    title
                    titleId
                    titleSlug
                    seasonSlug
                    displayTitle
                    posterUrl
                    runtimeMs
                    chapters {{
                      title
                      startPositionMs
                    }}
                    nextUpEntry {{
                      itemKind
                      itemId
                      playableTitle
                      posterUrl
                    }}
                    previousPlayable {{
                      itemKind
                      itemId
                      playableRef
                    }}
                    nextPlayable {{
                      itemKind
                      itemId
                      playableRef
                    }}
                    previousPlayableRef
                    nextPlayableRef
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;

    assert!(
        playable_response.errors.is_empty(),
        "{:?}",
        playable_response.errors
    );
    let playable_json = playable_response.data.into_json()?;
    assert_eq!(playable_json["playableForWatch"]["itemKind"], "EPISODE");
    assert_eq!(
        playable_json["playableForWatch"]["itemId"],
        first_episode_id
    );
    assert_eq!(playable_json["playableForWatch"]["title"], "Station Eleven");
    assert_eq!(
        playable_json["playableForWatch"]["titleId"],
        series_title_id
    );
    assert_eq!(
        playable_json["playableForWatch"]["titleSlug"],
        "station-eleven"
    );
    assert_eq!(playable_json["playableForWatch"]["seasonSlug"], "season-1");
    assert_eq!(
        playable_json["playableForWatch"]["displayTitle"],
        "Hawk from a Handsaw"
    );
    assert!(playable_json["playableForWatch"]["posterUrl"].is_null());
    assert_eq!(playable_json["playableForWatch"]["runtimeMs"], 90_000);
    assert_eq!(
        playable_json["playableForWatch"]["chapters"][0]["title"],
        "Cold Open"
    );
    assert_eq!(
        playable_json["playableForWatch"]["chapters"][1]["startPositionMs"],
        45_000
    );
    assert!(playable_json["playableForWatch"]["previousPlayable"].is_null());
    assert!(playable_json["playableForWatch"]["previousPlayableRef"].is_null());
    assert_eq!(
        playable_json["playableForWatch"]["nextUpEntry"]["playableTitle"],
        "Hurricane"
    );
    assert_eq!(
        playable_json["playableForWatch"]["nextUpEntry"]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        playable_json["playableForWatch"]["nextUpEntry"]["itemId"],
        second_episode_id
    );
    assert_eq!(
        playable_json["playableForWatch"]["nextPlayable"]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        playable_json["playableForWatch"]["nextPlayable"]["itemId"],
        second_episode_id
    );
    assert!(
        playable_json["playableForWatch"]["nextPlayableRef"]
            .as_str()
            .is_some_and(|value| value.starts_with("episode:"))
    );
    assert_eq!(
        playable_json["playableForWatch"]["nextPlayable"]["playableRef"],
        playable_json["playableForWatch"]["nextPlayableRef"]
    );

    let episode_media_id = episode_playable_ref
        .strip_prefix("episode:")
        .context("episode playable ref uses episode prefix")?;
    let bookmark = app
        .set_playback_bookmark_position(&authenticated_actor, episode_media_id, 65_000)?
        .context("episode bookmark was created")?;
    assert_eq!(bookmark.position_ms, 65_000);

    let resume_response = schema
        .execute(request_with_actor(
            r#"
            query {
              seriesTitle: playerTitle(librarySlug: "shows", titleSlug: "station-eleven") {
                resumeEntry {
                  itemKind
                  itemId
                  playableRef
                  playableTitle
                }
              }
              season: playerSeason(
                librarySlug: "shows"
                titleSlug: "station-eleven"
                seasonSlug: "season-1"
              ) {
                resumeEntry {
                  itemKind
                  itemId
                  playableRef
                  playableTitle
                }
              }
              playerHome {
                continueWatching {
                  itemKind
                  itemId
                  playableRef
                  playableTitle
                  primaryArtwork {
                    itemKind
                    imageType
                    status
                    source
                    url
                  }
                }
              }
            }
            "#,
            authenticated_actor.clone(),
        ))
        .await;
    assert!(
        resume_response.errors.is_empty(),
        "{:?}",
        resume_response.errors
    );
    let resume_json = resume_response.data.into_json()?;
    let continue_watching = resume_json["playerHome"]["continueWatching"]
        .as_array()
        .context("continue-watching array")?;
    assert_eq!(continue_watching.len(), 1);
    assert_eq!(continue_watching[0]["itemKind"], "EPISODE");
    assert_eq!(continue_watching[0]["itemId"], first_episode_id);
    assert_eq!(continue_watching[0]["playableRef"], episode_playable_ref);
    assert_eq!(continue_watching[0]["playableTitle"], "Hawk from a Handsaw");
    let continue_watching_artwork = &continue_watching[0]["primaryArtwork"];
    assert_eq!(continue_watching_artwork["itemKind"], "SERIES");
    assert_eq!(continue_watching_artwork["imageType"], "primary");
    assert_eq!(continue_watching_artwork["status"], "MISSING");
    assert!(continue_watching_artwork["source"].is_null());
    assert!(continue_watching_artwork["url"].is_null());
    assert_eq!(
        resume_json["seriesTitle"]["resumeEntry"]["playableRef"],
        episode_playable_ref
    );
    assert_eq!(
        resume_json["seriesTitle"]["resumeEntry"]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        resume_json["seriesTitle"]["resumeEntry"]["itemId"],
        first_episode_id
    );
    assert_eq!(resume_json["season"]["resumeEntry"]["itemKind"], "EPISODE");
    assert_eq!(
        resume_json["season"]["resumeEntry"]["itemId"],
        first_episode_id
    );
    assert_eq!(
        resume_json["season"]["resumeEntry"]["playableTitle"],
        "Hawk from a Handsaw"
    );

    let played_response = schema
        .execute(request_with_actor(
            &format!(
                r#"
                mutation {{
                  setUserItemPlayed(input: {{ itemRef: "{episode_playable_ref}", played: true }}) {{
                    played
                    playCount
                  }}
                }}
                "#
            ),
            authenticated_actor.clone(),
        ))
        .await;
    assert!(
        played_response.errors.is_empty(),
        "{:?}",
        played_response.errors
    );
    let played_json = played_response.data.into_json()?;
    assert_eq!(played_json["setUserItemPlayed"]["played"], true);
    assert_eq!(played_json["setUserItemPlayed"]["playCount"], 1);

    let progressed_response = schema
        .execute(request_with_actor(
            r#"
            query {
              seriesTitle: playerTitle(librarySlug: "shows", titleSlug: "station-eleven") {
                resumeEntry {
                  playableTitle
                }
                nextUpEntry {
                  itemKind
                  itemId
                  playableTitle
                }
              }
              season: playerSeason(
                librarySlug: "shows"
                titleSlug: "station-eleven"
                seasonSlug: "season-1"
              ) {
                resumeEntry {
                  playableTitle
                }
                nextUpEntry {
                  itemKind
                  itemId
                  playableTitle
                }
              }
              playerHome {
                continueWatching {
                  playableTitle
                }
                nextUp {
                  itemKind
                  itemId
                  playableTitle
                  primaryArtwork {
                    itemKind
                    imageType
                    status
                    source
                    url
                  }
                }
              }
            }
            "#,
            authenticated_actor,
        ))
        .await;
    assert!(
        progressed_response.errors.is_empty(),
        "{:?}",
        progressed_response.errors
    );
    let progressed_json = progressed_response.data.into_json()?;
    assert!(progressed_json["seriesTitle"]["resumeEntry"].is_null());
    assert_eq!(
        progressed_json["seriesTitle"]["nextUpEntry"]["playableTitle"],
        "Hurricane"
    );
    assert_eq!(
        progressed_json["seriesTitle"]["nextUpEntry"]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        progressed_json["seriesTitle"]["nextUpEntry"]["itemId"],
        second_episode_id
    );
    assert!(progressed_json["season"]["resumeEntry"].is_null());
    assert_eq!(
        progressed_json["season"]["nextUpEntry"]["playableTitle"],
        "Hurricane"
    );
    assert_eq!(
        progressed_json["season"]["nextUpEntry"]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        progressed_json["season"]["nextUpEntry"]["itemId"],
        second_episode_id
    );
    assert_eq!(
        progressed_json["playerHome"]["continueWatching"]
            .as_array()
            .context("continue-watching array after played")?
            .len(),
        1
    );
    assert_eq!(progressed_json["playerHome"]["continueWatching"][0]["playableTitle"], "Hurricane");
    assert_eq!(
        progressed_json["playerHome"]["nextUp"][0]["playableTitle"],
        "Hurricane"
    );
    assert_eq!(
        progressed_json["playerHome"]["nextUp"][0]["itemKind"],
        "EPISODE"
    );
    assert_eq!(
        progressed_json["playerHome"]["nextUp"][0]["itemId"],
        second_episode_id
    );
    let next_up_artwork = &progressed_json["playerHome"]["nextUp"][0]["primaryArtwork"];
    assert_eq!(next_up_artwork["itemKind"], "SERIES");
    assert_eq!(next_up_artwork["imageType"], "primary");
    assert_eq!(next_up_artwork["status"], "MISSING");
    assert!(next_up_artwork["source"].is_null());
    assert!(next_up_artwork["url"].is_null());
    Ok(())
}

#[tokio::test]
async fn incomplete_movie_and_series_detail_queries_return_null() -> Result<()> {
    run_datastore_case(
        "volt_api_library_catalog_incomplete_details",
        "library catalog incomplete details",
        |config, expected_engine| async move {
            incomplete_movie_and_series_detail_queries_return_null_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn incomplete_movie_and_series_detail_queries_return_null_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = config.database_path.clone();
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let (movie_id, series_id) = seed_incomplete_movie_and_series(&app, &database_path, "hidden")?;

    let response = schema
        .execute(admin_request(
            &app,
            &format!(
                r#"
                query {{
                  movie(id: "{movie_id}") {{
                    id
                  }}
                  seriesDetail(id: "{series_id}") {{
                    id
                  }}
                }}
                "#,
            ),
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert!(json["movie"].is_null());
    assert!(json["seriesDetail"].is_null());
    Ok(())
}

fn stub_technical_details() -> volt_model::library::MediaSourceTechnicalDetails {
    volt_model::library::MediaSourceTechnicalDetails {
        duration_ms: Some(90_000),
        container: Some("mp4".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("High".to_string()),
        video_level: Some("4.1".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: Some("1:1".to_string()),
        video_display_aspect_ratio: Some("16:9".to_string()),
        video_is_anamorphic: Some(false),
        video_chroma_subsampling: Some("4:2:0".to_string()),
        video_color_range: None,
        video_color_range_type: None,
        video_color_space: None,
        video_color_transfer: None,
        video_color_primaries: None,
        video_dovi_profile: None,
        video_dovi_level: None,
        video_dovi_bl_signal_compatibility_id: None,
        width: Some(1920),
        height: Some(1080),
        frame_rate: Some(23.976),
        bitrate_bps: Some(2_500_000),
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        attachment_tracks: Vec::new(),
        chapters: vec![
            volt_model::library::MediaChapter {
                title: Some("Cold Open".to_string()),
                start_position_ms: 0,
                end_position_ms: Some(45_000),
            },
            volt_model::library::MediaChapter {
                title: Some("First Contact".to_string()),
                start_position_ms: 45_000,
                end_position_ms: Some(90_000),
            },
        ],
    }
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
