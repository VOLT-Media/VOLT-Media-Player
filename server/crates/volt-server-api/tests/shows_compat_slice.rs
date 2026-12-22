use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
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
use volt_server_core::metadata::model::{ResolvedEpisodeMetadata, ResolvedSeriesMetadata};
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
        container: Some("mkv".to_string()),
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

fn resolved_episode_metadata(
    series_title: &str,
    season_number: u32,
    episode_number: u32,
    episode_title: &str,
    aired_on: &str,
) -> ResolvedEpisodeMetadata {
    ResolvedEpisodeMetadata {
        series: ResolvedSeriesMetadata {
            title: series_title.to_string(),
            sort_title: Some(series_title.to_string()),
            summary: None,
            year: Some(2021),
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
            enriched_at_ms: 1,
        },
        season_number,
        episode_number,
        absolute_number: None,
        title: episode_title.to_string(),
        summary: None,
        runtime_ms: Some(90_000),
        aired_on: Some(aired_on.to_string()),
        is_filler: false,
        is_recap: false,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("test".to_string()),
        enriched_at_ms: 1,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shows_compat_routes_should_list_seasons_and_episodes() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        shows_compat_routes_case(config, &root, expected_engine).await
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
        eprintln!("skipping PostgreSQL shows compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_shows_{}", uuid::Uuid::now_v7().simple());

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

async fn shows_compat_routes_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "shows-compat")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let user_id = actor.user_id().expect("authenticated user").to_string();
    let tv_path = media_root.join("tv");
    create_media_file(
        &tv_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode bytes",
    )?;
    create_media_file(
        &tv_path,
        "Station Eleven/Season 01/S01E03 - The Wheel of Fire.mkv",
        b"next episode bytes",
    )?;
    create_media_file(
        &tv_path,
        "Station Eleven/Season 01/S01E04 - Fourth Episode.mkv",
        b"later episode bytes",
    )?;
    create_media_file(
        &tv_path,
        "The Expanse/Season 01/S01E01 - Dulcinea.mkv",
        b"other episode bytes",
    )?;
    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Shows".to_string(),
            path: tv_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(&app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    for candidate in &candidates {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    let today = chrono::Utc::now().date_naive();
    let upcoming_air_date = today.to_string();
    let old_air_date = today
        .checked_sub_signed(chrono::Duration::days(10))
        .unwrap_or(today)
        .to_string();
    for candidate in candidates {
        let metadata = if candidate.media_source.relative_path.contains("S01E02") {
            resolved_episode_metadata("Station Eleven", 1, 2, "Hawk from a Handsaw", &old_air_date)
        } else if candidate.media_source.relative_path.contains("S01E03") {
            resolved_episode_metadata(
                "Station Eleven",
                1,
                3,
                "The Wheel of Fire",
                &upcoming_air_date,
            )
        } else if candidate.media_source.relative_path.contains("S01E04") {
            resolved_episode_metadata("Station Eleven", 1, 4, "Fourth Episode", &old_air_date)
        } else {
            resolved_episode_metadata("The Expanse", 1, 1, "Dulcinea", &old_air_date)
        };
        repository.resolve_episode_candidate(candidate.id, &metadata)?;
    }
    let root_id = root.id.to_string();
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4602,
    ))));

    let series_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}&ParentId={root_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_response.status(), StatusCode::OK);
    let series_body = to_bytes(series_response.into_body(), 64 * 1024).await?;
    let series_items: Value = serde_json::from_slice(&series_body)?;
    assert_eq!(series_items["TotalRecordCount"], 2);
    let series_items_array = series_items["Items"].as_array().expect("series items");
    let station_eleven = series_items_array
        .iter()
        .find(|item| item["Name"] == "Station Eleven")
        .expect("station eleven series");
    assert_eq!(station_eleven["Type"], "Series");
    assert!(
        series_items_array
            .iter()
            .any(|item| item["Name"] == "The Expanse" && item["Type"] == "Series")
    );
    let series_id = station_eleven["Id"]
        .as_str()
        .expect("series id")
        .to_string();

    let similar_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Similar?UserId={user_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(similar_response.status(), StatusCode::OK);
    let similar_body = to_bytes(similar_response.into_body(), 64 * 1024).await?;
    let similar: Value = serde_json::from_slice(&similar_body)?;
    assert_eq!(similar["TotalRecordCount"], 1);
    assert_eq!(similar["Items"][0]["Name"], "The Expanse");
    assert_eq!(similar["Items"][0]["Type"], "Series");

    let unauth_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/{series_id}/Seasons"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_response.status(), StatusCode::UNAUTHORIZED);

    let seasons_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/{series_id}/Seasons?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(seasons_response.status(), StatusCode::OK);
    let seasons_body = to_bytes(seasons_response.into_body(), 64 * 1024).await?;
    let seasons: Value = serde_json::from_slice(&seasons_body)?;
    assert_eq!(seasons["TotalRecordCount"], 1);
    assert_eq!(seasons["Items"][0]["Name"], "Season 1");
    assert_eq!(seasons["Items"][0]["Type"], "Season");
    assert_eq!(seasons["Items"][0]["IsFolder"], true);
    assert_eq!(
        seasons["Items"][0]["ParentId"].as_str(),
        Some(series_id.as_str())
    );
    assert_eq!(
        seasons["Items"][0]["SeriesId"].as_str(),
        Some(series_id.as_str())
    );
    assert_eq!(seasons["Items"][0]["IndexNumber"], 1);
    assert_eq!(seasons["Items"][0]["ChildCount"], 3);
    let season_item = seasons["Items"][0]
        .as_object()
        .context("season item should be an object")?;
    assert!(season_item.contains_key("OriginalTitle"));
    assert!(season_item["OriginalTitle"].is_null());
    assert!(season_item.contains_key("PremiereDate"));
    assert!(season_item["PremiereDate"].is_null());
    assert_eq!(
        season_item["ExternalUrls"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(
        season_item["ImageBlurHashes"]
            .as_object()
            .is_some_and(|hashes| hashes.is_empty())
    );
    let season_id = seasons["Items"][0]["Id"]
        .as_str()
        .expect("season id")
        .to_string();

    let missing_seasons_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Seasons?UserId={user_id}&IsMissing=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_seasons_response.status(), StatusCode::OK);
    let missing_seasons_body = to_bytes(missing_seasons_response.into_body(), 64 * 1024).await?;
    let missing_seasons: Value = serde_json::from_slice(&missing_seasons_body)?;
    assert_eq!(missing_seasons["TotalRecordCount"], 0);
    assert_eq!(missing_seasons["Items"].as_array().map(Vec::len), Some(0));

    let present_seasons_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Seasons?UserId={user_id}&isMissing=false"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(present_seasons_response.status(), StatusCode::OK);
    let present_seasons_body = to_bytes(present_seasons_response.into_body(), 64 * 1024).await?;
    let present_seasons: Value = serde_json::from_slice(&present_seasons_body)?;
    assert_eq!(present_seasons["TotalRecordCount"], 1);

    let episodes_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/{series_id}/Episodes?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(episodes_response.status(), StatusCode::OK);
    let episodes_body = to_bytes(episodes_response.into_body(), 64 * 1024).await?;
    let episodes: Value = serde_json::from_slice(&episodes_body)?;
    assert_eq!(episodes["TotalRecordCount"], 3);
    assert_eq!(episodes["Items"][0]["Name"], "Hawk from a Handsaw");
    assert_eq!(episodes["Items"][0]["Type"], "Episode");
    assert_eq!(episodes["Items"][0]["MediaType"], "Video");
    assert_eq!(
        episodes["Items"][0]["SeriesId"].as_str(),
        Some(series_id.as_str())
    );
    assert_eq!(
        episodes["Items"][0]["SeasonId"].as_str(),
        Some(season_id.as_str())
    );
    assert_eq!(
        episodes["Items"][0]["ParentId"].as_str(),
        Some(season_id.as_str())
    );
    assert_eq!(episodes["Items"][0]["IndexNumber"], 2);
    assert_eq!(episodes["Items"][0]["ParentIndexNumber"], 1);
    assert_eq!(episodes["Items"][0]["RunTimeTicks"], 900_000_000);
    assert!(
        episodes["Items"][0]["ProviderIds"]["VoltPlayableRef"]
            .as_str()
            .is_some_and(|value| value.starts_with("episode:"))
    );
    assert_eq!(episodes["Items"][1]["Name"], "The Wheel of Fire");
    assert_eq!(episodes["Items"][2]["Name"], "Fourth Episode");
    let first_episode_id = episodes["Items"][0]["Id"]
        .as_str()
        .expect("first episode id")
        .to_string();
    let next_episode_id = episodes["Items"][1]["Id"]
        .as_str()
        .expect("next episode id")
        .to_string();
    let third_episode_id = episodes["Items"][2]["Id"]
        .as_str()
        .expect("third episode id")
        .to_string();

    let missing_episodes_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&IsMissing=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_episodes_response.status(), StatusCode::OK);
    let missing_episodes_body = to_bytes(missing_episodes_response.into_body(), 64 * 1024).await?;
    let missing_episodes: Value = serde_json::from_slice(&missing_episodes_body)?;
    assert_eq!(missing_episodes["TotalRecordCount"], 0);
    assert_eq!(missing_episodes["Items"].as_array().map(Vec::len), Some(0));

    let present_episodes_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&isMissing=false"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(present_episodes_response.status(), StatusCode::OK);
    let present_episodes_body = to_bytes(present_episodes_response.into_body(), 64 * 1024).await?;
    let present_episodes: Value = serde_json::from_slice(&present_episodes_body)?;
    assert_eq!(present_episodes["TotalRecordCount"], 3);

    let start_item_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&StartItemId={next_episode_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(start_item_response.status(), StatusCode::OK);
    let start_item_body = to_bytes(start_item_response.into_body(), 64 * 1024).await?;
    let start_item: Value = serde_json::from_slice(&start_item_body)?;
    assert_eq!(start_item["TotalRecordCount"], 2);
    assert_eq!(
        start_item["Items"][0]["Id"].as_str(),
        Some(next_episode_id.as_str())
    );
    assert_eq!(
        start_item["Items"][1]["Id"].as_str(),
        Some(third_episode_id.as_str())
    );

    let adjacent_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&adjacentTo={first_episode_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(adjacent_response.status(), StatusCode::OK);
    let adjacent_body = to_bytes(adjacent_response.into_body(), 64 * 1024).await?;
    let adjacent: Value = serde_json::from_slice(&adjacent_body)?;
    assert_eq!(adjacent["TotalRecordCount"], 2);
    assert_eq!(
        adjacent["Items"][0]["Id"].as_str(),
        Some(first_episode_id.as_str())
    );
    assert_eq!(
        adjacent["Items"][1]["Id"].as_str(),
        Some(next_episode_id.as_str())
    );

    let random_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&SortBy=Random"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(random_response.status(), StatusCode::OK);
    let random_body = to_bytes(random_response.into_body(), 64 * 1024).await?;
    let random: Value = serde_json::from_slice(&random_body)?;
    assert_eq!(random["TotalRecordCount"], 3);
    assert_eq!(random["Items"].as_array().map(Vec::len), Some(3));

    let season_number_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&Season=1"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(season_number_response.status(), StatusCode::OK);
    let season_number_body = to_bytes(season_number_response.into_body(), 64 * 1024).await?;
    let season_number: Value = serde_json::from_slice(&season_number_body)?;
    assert_eq!(season_number["TotalRecordCount"], 3);

    let season_id_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&SeasonId={season_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(season_id_response.status(), StatusCode::OK);
    let season_id_body = to_bytes(season_id_response.into_body(), 64 * 1024).await?;
    let season_id_items: Value = serde_json::from_slice(&season_id_body)?;
    assert_eq!(season_id_items["TotalRecordCount"], 3);

    let paged_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/{series_id}/Episodes?UserId={user_id}&StartIndex=1&Limit=1"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(paged_response.status(), StatusCode::OK);
    let paged_body = to_bytes(paged_response.into_body(), 64 * 1024).await?;
    let paged: Value = serde_json::from_slice(&paged_body)?;
    assert_eq!(paged["StartIndex"], 1);
    assert_eq!(paged["TotalRecordCount"], 3);
    assert_eq!(paged["Items"].as_array().map(Vec::len), Some(1));

    let position_body = serde_json::to_vec(&serde_json::json!({
        "PlaybackPositionTicks": 700_000_000_u64
    }))?;
    let position_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/UserItems/{first_episode_id}/UserData?UserId={user_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(position_body))?,
        )
        .await?;
    assert_eq!(position_response.status(), StatusCode::OK);

    let episodes_with_position = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/Shows/{series_id}/Episodes?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let body = to_bytes(episodes_with_position.into_body(), 64 * 1024).await?;
    let episodes_with_position: Value = serde_json::from_slice(&body)?;
    assert!(
        episodes_with_position["Items"][0]["UserData"]["PlaybackPositionTicks"]
            .as_u64()
            .is_some_and(|ticks| ticks > 0),
        "a show's episode list says where to resume"
    );

    let next_up_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/NextUp?UserId={user_id}&Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(next_up_response.status(), StatusCode::OK);
    let next_up_body = to_bytes(next_up_response.into_body(), 64 * 1024).await?;
    let next_up: Value = serde_json::from_slice(&next_up_body)?;
    assert_eq!(next_up["TotalRecordCount"], 1);
    assert_eq!(
        next_up["Items"][0]["Id"].as_str(),
        Some(next_episode_id.as_str())
    );
    assert_eq!(next_up["Items"][0]["Name"], "The Wheel of Fire");

    let series_next_up_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Shows/NextUp?UserId={user_id}&SeriesId={series_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_next_up_response.status(), StatusCode::OK);
    let series_next_up_body = to_bytes(series_next_up_response.into_body(), 64 * 1024).await?;
    let series_next_up: Value = serde_json::from_slice(&series_next_up_body)?;
    assert_eq!(series_next_up["TotalRecordCount"], 1);
    assert_eq!(
        series_next_up["Items"][0]["Id"].as_str(),
        Some(next_episode_id.as_str())
    );

    let upcoming_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/Upcoming?UserId={user_id}&Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(upcoming_response.status(), StatusCode::OK);
    let upcoming_body = to_bytes(upcoming_response.into_body(), 64 * 1024).await?;
    let upcoming: Value = serde_json::from_slice(&upcoming_body)?;
    assert_eq!(upcoming["TotalRecordCount"], 1);
    assert_eq!(upcoming["Items"][0]["Name"], "The Wheel of Fire");
    assert_eq!(
        upcoming["Items"][0]["PremiereDate"].as_str(),
        Some(upcoming_air_date.as_str())
    );

    let bad_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Shows/not-a-uuid/Episodes?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_response.status(), StatusCode::BAD_REQUEST);

    // Marking a season marks each of its episodes, and the season then reads as watched.
    for (method, played) in [(Method::POST, true), (Method::DELETE, false)] {
        let marked = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/UserPlayedItems/{season_id}?UserId={user_id}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(marked.status(), StatusCode::OK);
        for list in ["Seasons", "Episodes"] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/Shows/{series_id}/{list}?UserId={user_id}"))
                        .header(AUTHORIZATION, format!("Bearer {token}"))
                        .body(Body::empty())?,
                )
                .await?;
            let body = to_bytes(response.into_body(), 64 * 1024).await?;
            let items: Value = serde_json::from_slice(&body)?;
            for item in items["Items"].as_array().context("items")? {
                assert_eq!(item["UserData"]["Played"], played, "{list}");
            }
        }
    }
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
