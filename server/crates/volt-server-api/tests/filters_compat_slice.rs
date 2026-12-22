use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::{
    MediaAudioTrack, MediaSourceTechnicalDetails, MediaSubtitleTrack, MetadataEnrichmentState,
    SubtitleDeliveryKind,
};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{
    ResolvedEpisodeMetadata, ResolvedMovieMetadata, ResolvedSeriesMetadata,
};
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "filters-compat-test".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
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
        audio_tracks: vec![
            MediaAudioTrack {
                stream_index: 1,
                codec: Some("aac".to_string()),
                profile: None,
                language: Some("eng".to_string()),
                channels: Some(2),
                bitrate_bps: Some(192_000),
                sample_rate_hz: Some(48_000),
                bit_depth: None,
                channel_layout: Some("stereo".to_string()),
                is_default: true,
                title: Some("English".to_string()),
            },
            MediaAudioTrack {
                stream_index: 2,
                codec: Some("aac".to_string()),
                profile: None,
                language: Some("jpn".to_string()),
                channels: Some(2),
                bitrate_bps: Some(192_000),
                sample_rate_hz: Some(48_000),
                bit_depth: None,
                channel_layout: Some("stereo".to_string()),
                is_default: false,
                title: Some("Japanese".to_string()),
            },
        ],
        subtitle_tracks: vec![
            MediaSubtitleTrack {
                stream_index: 3,
                codec: Some("subrip".to_string()),
                language: Some("eng".to_string()),
                is_default: false,
                is_forced: false,
                is_sdh: false,
                title: Some("English".to_string()),
                delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            },
            MediaSubtitleTrack {
                stream_index: 4,
                codec: Some("subrip".to_string()),
                language: Some("spa".to_string()),
                is_default: false,
                is_forced: false,
                is_sdh: false,
                title: Some("Spanish".to_string()),
                delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            },
        ],
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn movie_metadata(title: &str, release_year: u16, genres: &[&str]) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: None,
        summary: None,
        release_year: Some(release_year),
        poster_url: None,
        runtime_ms: None,
        status: None,
        studio: None,
        genres: genres.iter().map(|genre| genre.to_string()).collect(),
        language: None,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::LocalFallback,
        provider: None,
        enriched_at_ms: 0,
    }
}

fn seed_movie_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
    create_media_file(&library_path, "Dune (2021).mp4", b"dune video bytes")?;
    create_media_file(
        &library_path,
        "Interstellar (2014).mp4",
        b"interstellar video bytes",
    )?;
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
        let metadata = if candidate.media_source.display_name.contains("Dune") {
            movie_metadata("Dune", 2021, &["Science Fiction"])
        } else if candidate.media_source.display_name.contains("Interstellar") {
            movie_metadata("Interstellar", 2014, &["Science Fiction", "Drama"])
        } else {
            movie_metadata("Arrival", 2016, &["Drama"])
        };
        repository.resolve_movie_candidate(candidate.id, &metadata)?;
    }
    Ok(root.id.to_string())
}

fn seed_series_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("tv");
    create_media_file(
        &library_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode video bytes",
    )?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Shows".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    for candidate in &candidates {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    let candidate = candidates
        .into_iter()
        .next()
        .context("scanned series candidate")?;
    repository.resolve_episode_candidate(
        candidate.id,
        &ResolvedEpisodeMetadata {
            series: ResolvedSeriesMetadata {
                title: "Station Eleven".to_string(),
                sort_title: None,
                summary: None,
                year: Some(2020),
                first_aired_on: None,
                poster_url: None,
                runtime_ms: None,
                status: None,
                network: None,
                country: None,
                language: None,
                external_refs: Vec::new(),
                enrichment_state: MetadataEnrichmentState::SmgEnriched,
                provider: Some("test".to_string()),
                enriched_at_ms: 0,
            },
            season_number: 1,
            episode_number: 2,
            absolute_number: None,
            title: "Hawk from a Handsaw".to_string(),
            summary: None,
            runtime_ms: Some(90_000),
            aired_on: None,
            is_filler: false,
            is_recap: false,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some("test".to_string()),
            enriched_at_ms: 0,
        },
    )?;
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
        serde_json::from_slice(&body)?
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn filters_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        filters_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn filters_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/Filters")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn filters_should_return_jellyfin_shapes() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        filters_catalog_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn filters_should_reject_invalid_user_id() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        filters_should_reject_invalid_user_id_case(config, expected_engine).await
    })
    .await
}

async fn filters_should_reject_invalid_user_id_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = router(app);

    let (invalid_user, _body) = get_json(
        router.clone(),
        "/Items/Filters2?UserId=not-a-user-id",
        Some(&token),
    )
    .await?;

    assert_eq!(invalid_user, StatusCode::BAD_REQUEST);

    let (invalid_parent, _body) = get_json(
        router,
        "/Items/Filters?ParentId=not-a-library-id",
        Some(&token),
    )
    .await?;
    assert_eq!(invalid_parent, StatusCode::BAD_REQUEST);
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
        eprintln!("skipping PostgreSQL filters smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url).await?;
    let schema = format!("volt_api_filters_{}", uuid::Uuid::now_v7().simple());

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

async fn filters_catalog_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let library_id = seed_movie_catalog(&app, &token, root)?;
    let series_library_id = seed_series_catalog(&app, &token, root)?;
    let router = router(app);

    let (legacy_status, legacy) = get_json(
        router.clone(),
        "/Items/Filters?IncludeItemTypes=Movie,Series&MediaTypes=Video",
        Some(&token),
    )
    .await?;
    assert_eq!(legacy_status, StatusCode::OK);
    assert_eq!(legacy["Genres"].as_array().map(Vec::len), Some(2));
    assert_eq!(legacy["Genres"][0], "Drama");
    assert_eq!(legacy["Genres"][1], "Science Fiction");
    assert_eq!(legacy["Tags"].as_array().map(Vec::len), Some(0));
    assert_eq!(legacy["OfficialRatings"].as_array().map(Vec::len), Some(0));
    assert_eq!(legacy["Years"].as_array().map(Vec::len), Some(3));
    assert_eq!(legacy["Years"][0], 2014);
    assert_eq!(legacy["Years"][1], 2016);
    assert_eq!(legacy["Years"][2], 2021);

    let (parent_status, parent_body) = get_json(
        router.clone(),
        &format!("/Items/Filters?ParentId={library_id}&IncludeItemTypes=Movie"),
        Some(&token),
    )
    .await?;
    assert_eq!(parent_status, StatusCode::OK);
    assert_eq!(parent_body["Genres"].as_array().map(Vec::len), Some(2));
    assert_eq!(parent_body["Genres"][0], "Drama");
    assert_eq!(parent_body["Genres"][1], "Science Fiction");
    assert_eq!(parent_body["Years"].as_array().map(Vec::len), Some(3));

    let (series_status, series_body) = get_json(
        router.clone(),
        "/Items/Filters?IncludeItemTypes=Series&MediaTypes=Video",
        Some(&token),
    )
    .await?;
    assert_eq!(series_status, StatusCode::OK);
    assert_eq!(series_body["Genres"].as_array().map(Vec::len), Some(0));
    assert_eq!(series_body["Years"].as_array().map(Vec::len), Some(0));

    let (series_year_status, series_year_body) = get_json(
        router.clone(),
        "/Items/Filters?IncludeItemTypes=Series",
        Some(&token),
    )
    .await?;
    assert_eq!(series_year_status, StatusCode::OK);
    assert_eq!(series_year_body["Genres"].as_array().map(Vec::len), Some(0));
    assert_eq!(series_year_body["Years"].as_array().map(Vec::len), Some(1));
    assert_eq!(series_year_body["Years"][0], 2020);

    let (series_parent_status, series_parent_body) = get_json(
        router.clone(),
        &format!("/Items/Filters?ParentId={series_library_id}&IncludeItemTypes=Series"),
        Some(&token),
    )
    .await?;
    assert_eq!(series_parent_status, StatusCode::OK);
    assert_eq!(
        series_parent_body["Years"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(series_parent_body["Years"][0], 2020);

    let (filters_status, filters) = get_json(
        router.clone(),
        "/Items/Filters2?IncludeItemTypes=Movie,Series&Recursive=true",
        Some(&token),
    )
    .await?;
    assert_eq!(filters_status, StatusCode::OK);
    assert_eq!(filters["Genres"].as_array().map(Vec::len), Some(2));
    assert_eq!(filters["Genres"][0]["Name"], "Drama");
    assert_eq!(filters["Genres"][0]["Id"], "Drama");
    assert_eq!(filters["Genres"][1]["Name"], "Science Fiction");
    assert_eq!(filters["Genres"][1]["Id"], "Science Fiction");
    assert_eq!(filters["Tags"].as_array().map(Vec::len), Some(0));
    assert_eq!(filters["AudioLanguages"].as_array().map(Vec::len), Some(2));
    assert_eq!(filters["AudioLanguages"][0]["Name"], "eng");
    assert_eq!(filters["AudioLanguages"][0]["Value"], "eng");
    assert_eq!(filters["AudioLanguages"][1]["Name"], "jpn");
    assert_eq!(filters["AudioLanguages"][1]["Value"], "jpn");
    assert_eq!(
        filters["SubtitleLanguages"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(filters["SubtitleLanguages"][0]["Name"], "eng");
    assert_eq!(filters["SubtitleLanguages"][0]["Value"], "eng");
    assert_eq!(filters["SubtitleLanguages"][1]["Name"], "spa");
    assert_eq!(filters["SubtitleLanguages"][1]["Value"], "spa");

    let (default_filters_status, default_filters) =
        get_json(router.clone(), "/Items/Filters2", Some(&token)).await?;
    assert_eq!(default_filters_status, StatusCode::OK);
    assert_eq!(
        default_filters["AudioLanguages"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        default_filters["SubtitleLanguages"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let (camel_case_status, camel_case_filters) = get_json(
        router.clone(),
        "/Items/Filters2?includeItemTypes=Movie&isMovie=true",
        Some(&token),
    )
    .await?;
    assert_eq!(camel_case_status, StatusCode::OK);
    assert_eq!(
        camel_case_filters["Genres"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        camel_case_filters["AudioLanguages"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let (series_only_status, series_only_filters) = get_json(
        router.clone(),
        "/Items/Filters2?includeItemTypes=Movie,Series&isMovie=false&isSeries=true",
        Some(&token),
    )
    .await?;
    assert_eq!(series_only_status, StatusCode::OK);
    assert_eq!(
        series_only_filters["Genres"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        series_only_filters["AudioLanguages"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    for program_filter in ["isAiring", "IsSports", "isKids", "IsNews"] {
        let (program_status, program_filters) = get_json(
            router.clone(),
            &format!("/Items/Filters2?{program_filter}=true"),
            Some(&token),
        )
        .await?;
        assert_eq!(program_status, StatusCode::OK);
        assert_eq!(program_filters["Genres"].as_array().map(Vec::len), Some(0));
        assert_eq!(
            program_filters["AudioLanguages"].as_array().map(Vec::len),
            Some(0)
        );
        assert_eq!(
            program_filters["SubtitleLanguages"]
                .as_array()
                .map(Vec::len),
            Some(0)
        );
    }

    let (music_status, music_filters) = get_json(
        router,
        "/Items/Filters2?IncludeItemTypes=Audio&Recursive=true",
        Some(&token),
    )
    .await?;
    assert_eq!(music_status, StatusCode::OK);
    assert_eq!(
        music_filters["AudioLanguages"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(music_filters["Genres"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        music_filters["SubtitleLanguages"].as_array().map(Vec::len),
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
