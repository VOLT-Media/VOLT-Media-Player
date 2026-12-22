use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.search_enabled = false;
    config
}

fn store_library_repository(app: &Arc<App>) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    anyhow::bail!("app datastore is not configured")
}

fn create_media_file(root: &std::path::Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn stub_technical_details() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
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
        video_color_range: Some("SDR".to_string()),
        video_color_range_type: Some("Limited".to_string()),
        video_color_space: Some("bt709".to_string()),
        video_color_transfer: Some("bt709".to_string()),
        video_color_primaries: Some("bt709".to_string()),
        video_dovi_profile: None,
        video_dovi_level: None,
        video_dovi_bl_signal_compatibility_id: None,
        width: Some(1920),
        height: Some(1080),
        frame_rate: Some(24.0),
        bitrate_bps: Some(8_000_000),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn search_status_requires_operations_read_and_reports_foundation_state() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        search_status_requires_operations_read_and_reports_foundation_state_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn search_query_uses_catalog_fallback_when_backend_is_disabled() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        search_query_uses_catalog_fallback_when_backend_is_disabled_case(
            config,
            &root,
            expected_engine,
        )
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
        eprintln!("skipping PostgreSQL search status smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_search_status_{}", uuid::Uuid::now_v7().simple());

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

async fn search_status_requires_operations_read_and_reports_foundation_state_case(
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
              searchStatus {
                state
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());

    let response = schema
        .execute(
            GraphqlRequest::new(
                r#"
                query {
                  searchStatus {
                    state
                    backendKind
                    activeGenerationId
                    schemaVersion
                  }
                }
                "#,
            )
            .data(RequestActor {
                actor: app.system_actor(),
            }),
        )
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["searchStatus"]["state"], "DISABLED");
    assert_eq!(json["searchStatus"]["backendKind"], "MEILISEARCH");
    assert_eq!(json["searchStatus"]["activeGenerationId"], 0);
    Ok(())
}

async fn search_query_uses_catalog_fallback_when_backend_is_disabled_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());

    let anonymous = schema
        .execute(GraphqlRequest::new(
            r#"
            query {
              search(input: { query: "arrival" }) {
                status
              }
            }
            "#,
        ))
        .await;
    assert!(!anonymous.errors.is_empty());

    let actor = app.system_actor();
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(library.id))?
        .into_iter()
        .next()
        .context("candidate after scan")?;
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    app.resolve_pending_library_metadata(&actor, 10)?;

    let response = schema
        .execute(
            GraphqlRequest::new(
                r#"
                query {
                  search(input: { query: "arrival", topHitsLimit: 5, sectionLimit: 3 }) {
                    status
                    degradedReason
                    topHits {
                      documentId
                      ownerKind
                      sectionKind
                      resourceId
                      title
                      libraryIds
                    }
                    sections {
                      kind
                      totalHits
                      items {
                        documentId
                        title
                      }
                    }
                  }
                }
                "#,
            )
            .data(RequestActor { actor }),
        )
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    assert_eq!(json["search"]["status"], "DEGRADED");
    assert!(
        json["search"]["degradedReason"]
            .as_str()
            .unwrap_or_default()
            .contains("catalog")
    );
    assert_eq!(json["search"]["topHits"][0]["ownerKind"], "FIRST_PARTY");
    assert_eq!(json["search"]["topHits"][0]["sectionKind"], "MOVIES");
    assert_eq!(json["search"]["topHits"][0]["title"], "Arrival");
    assert_eq!(
        json["search"]["topHits"][0]["libraryIds"][0],
        library.id.to_string()
    );
    assert_eq!(json["search"]["sections"][0]["kind"], "MOVIES");
    assert_eq!(json["search"]["sections"][0]["totalHits"], 1);
    assert_eq!(
        json["search"]["sections"][0]["items"][0]["title"],
        "Arrival"
    );
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
