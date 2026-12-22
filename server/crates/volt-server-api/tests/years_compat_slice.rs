use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
}

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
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
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn seed_year_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
    create_media_file(&library_path, "Dune (2021).mp4", b"dune bytes")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;

    Ok(root.id.to_string())
}

async fn get_json(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn years_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        years_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn years_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = get_json(router, "/Years", None).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn years_should_return_catalog_production_years() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        years_catalog_case(config, &root, "years-owner", expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn years_should_validate_query_values() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        years_should_validate_query_values_case(config, expected_engine).await
    })
    .await
}

async fn years_should_validate_query_values_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "years-validation-owner")?;
    let router = router(app);

    let (bad_start, _body) = get_json(router.clone(), "/Years?StartIndex=-1", Some(&token)).await?;
    assert_eq!(bad_start, StatusCode::BAD_REQUEST);

    let (bad_limit, _body) = get_json(router.clone(), "/Years?Limit=0", Some(&token)).await?;
    assert_eq!(bad_limit, StatusCode::BAD_REQUEST);

    let (bad_parent, _body) =
        get_json(router.clone(), "/Years?ParentId=not-a-uuid", Some(&token)).await?;
    assert_eq!(bad_parent, StatusCode::BAD_REQUEST);

    let (bad_year, _body) = get_json(router, "/Years/-1", Some(&token)).await?;
    assert_eq!(bad_year, StatusCode::BAD_REQUEST);

    Ok(())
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
        eprintln!("skipping PostgreSQL years smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_years_{}", uuid::Uuid::now_v7().simple());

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

async fn years_catalog_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let root_id = seed_year_catalog(&app, &token, root)?;
    let router = router(app);

    let (status, body) = get_json(router.clone(), "/Years", Some(&token)).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["TotalRecordCount"], 2);
    assert_eq!(body["Items"][0]["Name"], "2016");
    assert_eq!(body["Items"][0]["Type"], "Year");
    assert_eq!(body["Items"][0]["ProductionYear"], 2016);
    assert_eq!(body["Items"][1]["Name"], "2021");

    let (paged_status, paged_body) = get_json(
        router.clone(),
        "/Years?SortOrder=Descending&Limit=1",
        Some(&token),
    )
    .await?;
    assert_eq!(paged_status, StatusCode::OK);
    assert_eq!(paged_body["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(paged_body["Items"][0]["Name"], "2021");

    let (parent_status, parent_body) = get_json(
        router.clone(),
        &format!("/Years?ParentId={root_id}&StartIndex=1"),
        Some(&token),
    )
    .await?;
    assert_eq!(parent_status, StatusCode::OK);
    assert_eq!(parent_body["StartIndex"], 1);
    assert_eq!(parent_body["Items"][0]["Name"], "2021");

    let (movie_filter_status, movie_filter_body) = get_json(
        router.clone(),
        "/Years?IncludeItemTypes=Movie&MediaTypes=Video",
        Some(&token),
    )
    .await?;
    assert_eq!(movie_filter_status, StatusCode::OK);
    assert_eq!(movie_filter_body["TotalRecordCount"], 2);
    assert_eq!(movie_filter_body["Items"][0]["Name"], "2016");

    let (series_filter_status, series_filter_body) = get_json(
        router.clone(),
        "/Years?includeItemTypes=Series",
        Some(&token),
    )
    .await?;
    assert_eq!(series_filter_status, StatusCode::OK);
    assert_eq!(series_filter_body["TotalRecordCount"], 0);
    assert_eq!(
        series_filter_body["Items"].as_array().map(Vec::len),
        Some(0)
    );

    let (audio_filter_status, audio_filter_body) =
        get_json(router.clone(), "/Years?MediaTypes=Audio", Some(&token)).await?;
    assert_eq!(audio_filter_status, StatusCode::OK);
    assert_eq!(audio_filter_body["TotalRecordCount"], 0);
    assert_eq!(audio_filter_body["Items"].as_array().map(Vec::len), Some(0));

    let (exclude_movie_status, exclude_movie_body) = get_json(
        router.clone(),
        "/Years?ExcludeItemTypes=Movie",
        Some(&token),
    )
    .await?;
    assert_eq!(exclude_movie_status, StatusCode::OK);
    assert_eq!(exclude_movie_body["TotalRecordCount"], 0);
    assert_eq!(
        exclude_movie_body["Items"].as_array().map(Vec::len),
        Some(0)
    );

    let (detail_status, detail_body) =
        get_json(router.clone(), "/Years/2016", Some(&token)).await?;
    assert_eq!(detail_status, StatusCode::OK);
    assert_eq!(detail_body["Name"], "2016");
    assert_eq!(detail_body["Type"], "Year");

    let (missing_status, _body) = get_json(router, "/Years/1999", Some(&token)).await?;
    assert_eq!(missing_status, StatusCode::NOT_FOUND);

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
