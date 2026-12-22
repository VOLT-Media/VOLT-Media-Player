use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::MetadataEnrichmentState;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::ResolvedMovieMetadata;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Owner Web".to_string(),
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
        chapters: Vec::new(),
    }
}

fn movie_metadata(
    title: &str,
    release_year: u16,
    studio: &str,
    genres: &[&str],
) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: None,
        summary: None,
        release_year: Some(release_year),
        poster_url: None,
        runtime_ms: None,
        status: None,
        studio: Some(studio.to_string()),
        genres: genres.iter().map(|genre| genre.to_string()).collect(),
        language: None,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::LocalFallback,
        provider: None,
        enriched_at_ms: 0,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn search_hints_should_return_jellyfin_compatible_media_hints() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        search_hints_case(config, &root, expected_engine).await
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
        eprintln!("skipping PostgreSQL search hints smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_search_hints_{}", uuid::Uuid::now_v7().simple());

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

async fn search_hints_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "search-compat")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let user_id = actor.user_id().expect("authenticated user").to_string();
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
    create_media_file(
        &library_path,
        "Arrival Beyond (2018).mp4",
        b"arrival sequel bytes",
    )?;
    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(&app)?;
    for candidate in app.library_ingest_candidates(&actor, None)? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
        let metadata = if candidate.media_source.display_name.contains("Beyond") {
            movie_metadata("Arrival Beyond", 2018, "Volt Studios", &["Drama"])
        } else {
            movie_metadata("Arrival", 2016, "Paramount", &["Drama", "Science Fiction"])
        };
        repository.resolve_movie_candidate(candidate.id, &metadata)?;
    }
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4601,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Search/Hints?searchTerm=arrival")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let missing_term = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Search/Hints?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_term.status(), StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=arrival&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let hints: Value = serde_json::from_slice(&body)?;
    assert_eq!(hints["TotalRecordCount"], 2);
    assert_eq!(hints["SearchHints"].as_array().map(Vec::len), Some(2));
    assert_eq!(hints["SearchHints"][0]["Name"].as_str(), Some("Arrival"));
    assert_eq!(hints["SearchHints"][0]["Type"].as_str(), Some("Movie"));
    assert_eq!(hints["SearchHints"][0]["MediaType"].as_str(), Some("Video"));
    assert_eq!(hints["SearchHints"][0]["ProductionYear"], 2016);
    assert_eq!(
        hints["SearchHints"][0]["MatchedTerm"].as_str(),
        Some("arrival")
    );
    assert_eq!(
        hints["SearchHints"][0]["Id"].as_str(),
        hints["SearchHints"][0]["ItemId"].as_str()
    );
    assert_eq!(
        hints["SearchHints"][1]["Name"].as_str(),
        Some("Arrival Beyond")
    );
    assert_eq!(hints["SearchHints"][1]["ProductionYear"], 2018);

    let paged = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=arrival&Limit=1"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(paged.status(), StatusCode::OK);
    let paged_body = to_bytes(paged.into_body(), 64 * 1024).await?;
    let paged_hints: Value = serde_json::from_slice(&paged_body)?;
    assert_eq!(paged_hints["TotalRecordCount"], 2);
    assert_eq!(paged_hints["SearchHints"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        paged_hints["SearchHints"][0]["Name"].as_str(),
        Some("Arrival")
    );

    let second_page = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=arrival&StartIndex=1&Limit=1"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(second_page.status(), StatusCode::OK);
    let second_page_body = to_bytes(second_page.into_body(), 64 * 1024).await?;
    let second_page_hints: Value = serde_json::from_slice(&second_page_body)?;
    assert_eq!(second_page_hints["TotalRecordCount"], 2);
    assert_eq!(
        second_page_hints["SearchHints"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        second_page_hints["SearchHints"][0]["Name"].as_str(),
        Some("Arrival Beyond")
    );

    let genre_only = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=drama&IncludeMedia=false&IncludeGenres=true&IncludeStudios=false"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(genre_only.status(), StatusCode::OK);
    let genre_body = to_bytes(genre_only.into_body(), 64 * 1024).await?;
    let genre_hints: Value = serde_json::from_slice(&genre_body)?;
    assert_eq!(genre_hints["TotalRecordCount"], 1);
    assert_eq!(genre_hints["SearchHints"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        genre_hints["SearchHints"][0]["Name"].as_str(),
        Some("Drama")
    );
    assert_eq!(
        genre_hints["SearchHints"][0]["Type"].as_str(),
        Some("Genre")
    );
    assert_eq!(genre_hints["SearchHints"][0]["IsFolder"], true);

    let studio_only = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=paramount&IncludeMedia=false&IncludeGenres=false&IncludeStudios=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(studio_only.status(), StatusCode::OK);
    let studio_body = to_bytes(studio_only.into_body(), 64 * 1024).await?;
    let studio_hints: Value = serde_json::from_slice(&studio_body)?;
    assert_eq!(studio_hints["TotalRecordCount"], 1);
    assert_eq!(
        studio_hints["SearchHints"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        studio_hints["SearchHints"][0]["Name"].as_str(),
        Some("Paramount")
    );
    assert_eq!(
        studio_hints["SearchHints"][0]["Type"].as_str(),
        Some("Studio")
    );
    assert_eq!(studio_hints["SearchHints"][0]["IsFolder"], true);

    let no_categories = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=drama&IncludeMedia=false&IncludeGenres=false&IncludeStudios=false"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(no_categories.status(), StatusCode::OK);
    let no_categories_body = to_bytes(no_categories.into_body(), 64 * 1024).await?;
    let no_category_hints: Value = serde_json::from_slice(&no_categories_body)?;
    assert_eq!(no_category_hints["TotalRecordCount"], 0);
    assert_eq!(
        no_category_hints["SearchHints"].as_array().map(Vec::len),
        Some(0)
    );

    for program_filter in ["IsNews", "isKids", "IsSports"] {
        let program_category = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!(
                        "/Search/Hints?UserId={user_id}&searchTerm=arrival&{program_filter}=true"
                    ))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(program_category.status(), StatusCode::OK);
        let program_category_body = to_bytes(program_category.into_body(), 64 * 1024).await?;
        let program_category_hints: Value = serde_json::from_slice(&program_category_body)?;
        assert_eq!(program_category_hints["TotalRecordCount"], 0);
        assert_eq!(
            program_category_hints["SearchHints"]
                .as_array()
                .map(Vec::len),
            Some(0)
        );
    }

    let excluded = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Search/Hints?UserId={user_id}&searchTerm=arrival&IncludeItemTypes=Series"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(excluded.status(), StatusCode::OK);
    let excluded_body = to_bytes(excluded.into_body(), 64 * 1024).await?;
    let excluded_hints: Value = serde_json::from_slice(&excluded_body)?;
    assert_eq!(excluded_hints["TotalRecordCount"], 0);
    assert_eq!(
        excluded_hints["SearchHints"].as_array().map(Vec::len),
        Some(0)
    );

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
