#[path = "support/listen.rs"]
mod listen;
use listen::listen;

mod support;

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, LOCATION};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::artwork::graphql::{
    CLEAR_PRIMARY_ARTWORK_MUTATION, LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY,
    LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY, LOAD_PRIMARY_ARTWORK_QUERY,
    PRIMARY_ARTWORK_EVENT_HISTORY_QUERY, PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION,
};
use volt_model::artwork::{PRIMARY_ARTWORK_UPDATED_TOPIC, PrimaryArtworkUpdated};
use volt_model::library::{LibraryItemKind, MetadataEnrichmentState};
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_api::{build_router, build_schema};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{
    ResolvedEpisodeMetadata, ResolvedMovieMetadata, ResolvedSeriesMetadata,
};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const POSTER_URL: &str = "https://images.example.test/poster.jpg";
const SERIES_POSTER_URL: &str = "https://images.example.test/station-eleven-poster.jpg";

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

fn enriched_movie_metadata() -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: "Arrival".to_string(),
        sort_title: Some("Arrival".to_string()),
        summary: Some("An enriched movie summary.".to_string()),
        release_year: Some(2016),
        poster_url: Some(POSTER_URL.to_string()),
        runtime_ms: Some(6_900_000),
        status: Some("released".to_string()),
        studio: Some("Paramount".to_string()),
        genres: Vec::new(),
        language: Some("eng".to_string()),
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("test".to_string()),
        enriched_at_ms: 1,
    }
}

fn enriched_episode_metadata() -> ResolvedEpisodeMetadata {
    ResolvedEpisodeMetadata {
        series: ResolvedSeriesMetadata {
            title: "Station Eleven".to_string(),
            sort_title: Some("Station Eleven".to_string()),
            summary: Some("An enriched series summary.".to_string()),
            year: Some(2021),
            first_aired_on: Some("2021-12-16".to_string()),
            poster_url: Some(SERIES_POSTER_URL.to_string()),
            runtime_ms: Some(3_000_000),
            status: Some("ended".to_string()),
            network: Some("HBO Max".to_string()),
            country: Some("US".to_string()),
            language: Some("eng".to_string()),
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some("test".to_string()),
            enriched_at_ms: 1,
        },
        season_number: 1,
        episode_number: 2,
        absolute_number: None,
        title: "Hawk from a Handsaw".to_string(),
        summary: Some("An enriched episode summary.".to_string()),
        runtime_ms: Some(3_000_000),
        aired_on: Some("2021-12-16".to_string()),
        is_filler: false,
        is_recap: false,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("test".to_string()),
        enriched_at_ms: 1,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn item_image_routes_should_redirect_to_primary_poster_url() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_image_routes_case(config, "images-compat", expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn user_and_named_facet_image_routes_should_report_absent_images() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        user_and_named_facet_image_routes_case(config, "images-absence", expected_engine).await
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
        eprintln!("skipping PostgreSQL image compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_image_compat_{}", uuid::Uuid::now_v7().simple());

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

async fn user_and_named_facet_image_routes_case(
    config: AppConfig,
    client_device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, client_device_id)?;
    let actor = app.authenticate_access_token(&token, false)?;
    let user_id = actor.user_id().expect("authenticated user").to_string();
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4605,
        )))),
    )?;
    let cases = [
        (Method::GET, "/UserImage".to_string(), StatusCode::NOT_FOUND),
        (
            Method::HEAD,
            format!("/UserImage?userId={user_id}"),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            format!("/Users/{user_id}/Images/Primary"),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            format!("/Users/{user_id}/Images/Primary/0"),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Users/not-a-uuid/Images/Primary".to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::GET,
            "/Artists/Jon%20Hopkins/Images/Primary/0".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Genres/Drama/Images/Primary".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Genres/Drama/Images/Primary/0".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::HEAD,
            "/MusicGenres/Rock/Images/Primary".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/MusicGenres/Rock/Images/Primary/0".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Persons/Amy%20Adams/Images/Primary".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Persons/Amy%20Adams/Images/Primary/0".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/Studios/Paramount/Images/Primary".to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::HEAD,
            "/Studios/Paramount/Images/Primary/0".to_string(),
            StatusCode::NOT_FOUND,
        ),
    ];

    for (method, uri, expected_status) in cases {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), expected_status, "{method} {uri}");
    }

    let profile_bytes = b"volt-profile-image";
    let upload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/UserImage")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "image/png; charset=utf-8")
                .body(Body::from("dm9sdC1wcm9maWxlLWltYWdl"))?,
        )
        .await?;
    assert_eq!(upload_response.status(), StatusCode::NO_CONTENT);

    let profile_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/UserImage")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(profile_response.status(), StatusCode::OK);
    assert_eq!(
        profile_response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    let profile_body = to_bytes(profile_response.into_body(), 64 * 1024).await?;
    assert_eq!(profile_body.as_ref(), profile_bytes);

    let legacy_profile_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Images/Primary/0"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_profile_response.status(), StatusCode::OK);

    let delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}/Images/Primary/0"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);

    let deleted_profile_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/UserImage")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(deleted_profile_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

async fn item_image_routes_case(
    config: AppConfig,
    client_device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let temp = tempdir()?;
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, client_device_id)?;
    let actor = app.authenticate_access_token(&token, false)?;
    let user_id = actor.user_id().expect("authenticated user").to_string();
    let library_path = temp.path().join("media");
    create_media_file(&library_path, "movies/Arrival (2016).mp4", b"arrival bytes")?;
    create_media_file(
        &library_path,
        "series/Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"station eleven bytes",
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
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    for candidate in &candidates {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    let movie_candidate = candidates
        .iter()
        .find(|candidate| {
            std::path::Path::new(&candidate.media_source.relative_path)
                .ends_with("movies/Arrival (2016).mp4")
        })
        .context("movie candidate after scan")?;
    repository.resolve_movie_candidate(movie_candidate.id, &enriched_movie_metadata())?;
    let episode_candidate = candidates
        .iter()
        .find(|candidate| candidate.media_source.relative_path.contains("S01E02"))
        .context("episode candidate after scan")?;
    repository.resolve_episode_candidate(episode_candidate.id, &enriched_episode_metadata())?;
    let series = repository
        .list_series(&[root.id])?
        .into_iter()
        .find(|series| series.title == "Station Eleven")
        .context("resolved series")?;
    let season = repository
        .list_seasons_for_series(series.id)?
        .into_iter()
        .find(|season| season.season_number == 1)
        .context("resolved season")?;
    let season_id = season.id.to_string();
    let root_id = root.id.to_string();
    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4604,
        )))),
    )?;
    let schema = build_schema(app.clone());

    let items_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}&ParentId={root_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(items_response.status(), StatusCode::OK);
    let items_body = to_bytes(items_response.into_body(), 64 * 1024).await?;
    let items: Value = serde_json::from_slice(&items_body)?;
    let movie_id = item_id_by_name(&items, "Arrival")?;
    let series_id = item_id_by_name(&items, "Station Eleven")?;

    let image_infos_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(image_infos_response.status(), StatusCode::OK);
    let image_infos_body = to_bytes(image_infos_response.into_body(), 64 * 1024).await?;
    let image_infos: Value = serde_json::from_slice(&image_infos_body)?;
    assert_primary_image_info(&image_infos, POSTER_URL)?;

    let reorder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{movie_id}/Images/Primary/0/Index?NewIndex=0"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(reorder_response.status(), StatusCode::NO_CONTENT);

    let missing_new_index_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/Images/Primary/0/Index"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_new_index_response.status(), StatusCode::BAD_REQUEST);

    let unknown_reorder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{}/Images/Primary/0/Index?NewIndex=0",
                    uuid::Uuid::now_v7()
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unknown_reorder_response.status(), StatusCode::NOT_FOUND);

    let image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images/Primary?maxWidth=300"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(image_response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        image_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(POSTER_URL)
    );

    let image_head_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri(format!("/Items/{movie_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(image_head_response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        image_head_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(POSTER_URL)
    );

    let remote_artwork_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            format!(
                r#"
                query {{
                  primaryArtwork(itemId: "{movie_id}") {{
                    itemKind
                    itemId
                    libraryRootId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(remote_artwork_response.errors.is_empty());
    let remote_artwork_json = remote_artwork_response.data.into_json()?;
    let remote_artwork = &remote_artwork_json["primaryArtwork"];
    assert_eq!(remote_artwork["itemKind"], "MOVIE");
    assert_eq!(
        uuid::Uuid::parse_str(remote_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(remote_artwork["imageType"], "primary");
    assert_eq!(remote_artwork["status"], "AVAILABLE");
    assert_eq!(remote_artwork["source"], "REMOTE");
    assert_eq!(remote_artwork["url"], POSTER_URL);
    assert!(remote_artwork["contentType"].is_null());
    assert!(remote_artwork["contentLengthBytes"].is_null());

    let indexed_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images/Primary/0"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(indexed_response.status(), StatusCode::TEMPORARY_REDIRECT);

    let legacy_indexed_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/{movie_id}/Images/Primary/0/cachetag/jpg/300/0/0/0"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        legacy_indexed_response.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        legacy_indexed_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(POSTER_URL)
    );

    let legacy_indexed_head_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri(format!(
                    "/Items/{movie_id}/Images/Primary/0/cachetag/jpg/300/0/0/0"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        legacy_indexed_head_response.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        legacy_indexed_head_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(POSTER_URL)
    );

    let remote_images_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/RemoteImages"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remote_images_response.status(), StatusCode::OK);
    let remote_images_body = to_bytes(remote_images_response.into_body(), 64 * 1024).await?;
    let remote_images: Value = serde_json::from_slice(&remote_images_body)?;
    assert_eq!(remote_images["TotalRecordCount"], 1);
    assert_eq!(remote_images["Providers"][0], "Volt");
    assert_eq!(remote_images["Images"][0]["ProviderName"], "Volt");
    assert_eq!(remote_images["Images"][0]["Type"], "Primary");
    assert_eq!(remote_images["Images"][0]["Url"], POSTER_URL);
    assert_eq!(remote_images["Images"][0]["ThumbnailUrl"], POSTER_URL);

    let filtered_remote_images_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/{movie_id}/RemoteImages?Type=Backdrop&ProviderName=Volt"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(filtered_remote_images_response.status(), StatusCode::OK);
    let filtered_remote_images_body =
        to_bytes(filtered_remote_images_response.into_body(), 64 * 1024).await?;
    let filtered_remote_images: Value = serde_json::from_slice(&filtered_remote_images_body)?;
    assert_eq!(filtered_remote_images["TotalRecordCount"], 0);
    assert!(
        filtered_remote_images["Images"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        filtered_remote_images["Providers"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let remote_providers_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/RemoteImages/Providers"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remote_providers_response.status(), StatusCode::OK);
    let remote_providers_body = to_bytes(remote_providers_response.into_body(), 64 * 1024).await?;
    let remote_providers: Value = serde_json::from_slice(&remote_providers_body)?;
    assert_eq!(remote_providers[0]["Name"], "Volt");
    assert_eq!(remote_providers[0]["SupportedImages"][0], "Primary");

    let remote_download_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{movie_id}/RemoteImages/Download?Type=Primary&ImageUrl={POSTER_URL}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remote_download_response.status(), StatusCode::NO_CONTENT);

    let implicit_url_download_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{movie_id}/RemoteImages/Download?Type=Primary"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        implicit_url_download_response.status(),
        StatusCode::NO_CONTENT
    );

    let mismatched_remote_download_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{movie_id}/RemoteImages/Download?Type=Primary&ImageUrl=https://images.example.test/not-arrival.jpg"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        mismatched_remote_download_response.status(),
        StatusCode::NOT_FOUND
    );

    let series_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{series_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        series_image_response.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        series_image_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(SERIES_POSTER_URL)
    );

    let series_image_infos_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{series_id}/Images"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_image_infos_response.status(), StatusCode::OK);
    let series_image_infos_body =
        to_bytes(series_image_infos_response.into_body(), 64 * 1024).await?;
    let series_image_infos: Value = serde_json::from_slice(&series_image_infos_body)?;
    assert_primary_image_info(&series_image_infos, SERIES_POSTER_URL)?;

    let series_remote_images_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{series_id}/RemoteImages"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_remote_images_response.status(), StatusCode::OK);
    let series_remote_images_body =
        to_bytes(series_remote_images_response.into_body(), 64 * 1024).await?;
    let series_remote_images: Value = serde_json::from_slice(&series_remote_images_body)?;
    assert_eq!(series_remote_images["TotalRecordCount"], 1);
    assert_eq!(series_remote_images["Images"][0]["Url"], SERIES_POSTER_URL);

    let season_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{season_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        season_image_response.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        season_image_response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(SERIES_POSTER_URL)
    );

    let season_image_infos_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{season_id}/Images"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(season_image_infos_response.status(), StatusCode::OK);
    let season_image_infos_body =
        to_bytes(season_image_infos_response.into_body(), 64 * 1024).await?;
    let season_image_infos: Value = serde_json::from_slice(&season_image_infos_body)?;
    assert_primary_image_info(&season_image_infos, SERIES_POSTER_URL)?;

    let season_remote_images_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{season_id}/RemoteImages"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(season_remote_images_response.status(), StatusCode::OK);
    let season_remote_images_body =
        to_bytes(season_remote_images_response.into_body(), 64 * 1024).await?;
    let season_remote_images: Value = serde_json::from_slice(&season_remote_images_body)?;
    assert_eq!(season_remote_images["TotalRecordCount"], 1);
    assert_eq!(season_remote_images["Images"][0]["Url"], SERIES_POSTER_URL);

    let uploaded_image_bytes = b"hello-volt-image";
    let upload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "image/png")
                .body(Body::from("aGVsbG8tdm9sdC1pbWFnZQ=="))?,
        )
        .await?;
    assert_eq!(upload_response.status(), StatusCode::NO_CONTENT);

    let uploaded_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(uploaded_image_response.status(), StatusCode::OK);
    assert_eq!(
        uploaded_image_response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    let uploaded_body = to_bytes(uploaded_image_response.into_body(), 64 * 1024).await?;
    assert_eq!(uploaded_body.as_ref(), uploaded_image_bytes);

    let uploaded_image_infos_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(uploaded_image_infos_response.status(), StatusCode::OK);
    let uploaded_image_infos_body =
        to_bytes(uploaded_image_infos_response.into_body(), 64 * 1024).await?;
    let uploaded_image_infos: Value = serde_json::from_slice(&uploaded_image_infos_body)?;
    let uploaded_path = uploaded_image_infos[0]["Path"]
        .as_str()
        .context("uploaded primary image path")?;
    assert!(uploaded_path.starts_with(&format!("/artwork/items/{movie_id}/primary?tag=")));

    let uploaded_native_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uploaded_path)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(uploaded_native_image_response.status(), StatusCode::OK);
    assert_eq!(
        uploaded_native_image_response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        uploaded_native_image_response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some(uploaded_image_bytes.len().to_string().as_str())
    );
    assert_eq!(
        uploaded_native_image_response
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        Some("private, max-age=31536000, immutable")
    );
    let uploaded_native_body =
        to_bytes(uploaded_native_image_response.into_body(), 64 * 1024).await?;
    assert_eq!(uploaded_native_body.as_ref(), uploaded_image_bytes);

    let uploaded_native_head_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri(uploaded_path)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(uploaded_native_head_response.status(), StatusCode::OK);
    assert_eq!(
        uploaded_native_head_response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some(uploaded_image_bytes.len().to_string().as_str())
    );
    assert_eq!(
        uploaded_native_head_response
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        Some("private, max-age=31536000, immutable")
    );

    let uploaded_artwork_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            format!(
                r#"
                query {{
                  primaryArtwork(itemId: "{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForItem(itemRef: "movie:{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForPlayable(playableRef: "movie:{movie_id}") {{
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
                "#
            ),
        ))
        .await;
    assert!(uploaded_artwork_response.errors.is_empty());
    let uploaded_artwork_json = uploaded_artwork_response.data.into_json()?;
    let uploaded_artwork = &uploaded_artwork_json["primaryArtwork"];
    assert_eq!(uploaded_artwork["itemKind"], "MOVIE");
    assert_eq!(
        uuid::Uuid::parse_str(uploaded_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(uploaded_artwork["imageType"], "primary");
    assert_eq!(uploaded_artwork["status"], "AVAILABLE");
    assert_eq!(uploaded_artwork["source"], "UPLOADED");
    assert_eq!(uploaded_artwork["url"], uploaded_path);
    assert_eq!(uploaded_artwork["contentType"], "image/png");
    assert_eq!(
        uploaded_artwork["contentLengthBytes"].as_u64(),
        Some(u64::try_from(uploaded_image_bytes.len())?)
    );

    let unauthenticated_native_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uploaded_path)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_native_image_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let artwork_events = app.datastore().event_log_store().list_events().await?;
    let upload_event = artwork_events
        .iter()
        .rev()
        .find(|event| event.topic.0 == PRIMARY_ARTWORK_UPDATED_TOPIC)
        .context("primary artwork upload event")?;
    let upload_payload: PrimaryArtworkUpdated =
        serde_json::from_value(upload_event.payload.clone())?;
    assert_eq!(upload_payload.item_kind, LibraryItemKind::Movie);
    assert_eq!(
        uuid::Uuid::parse_str(&upload_payload.item_id)?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(upload_payload.image_type, "primary");
    assert_eq!(upload_payload.url.as_deref(), Some(uploaded_path));

    let delete_uploaded_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Items/{movie_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_uploaded_response.status(), StatusCode::NO_CONTENT);

    let artwork_events = app.datastore().event_log_store().list_events().await?;
    let delete_event = artwork_events
        .last()
        .context("primary artwork delete event")?;
    assert_eq!(delete_event.topic.0, PRIMARY_ARTWORK_UPDATED_TOPIC);
    let delete_payload: PrimaryArtworkUpdated =
        serde_json::from_value(delete_event.payload.clone())?;
    assert_eq!(delete_payload.item_kind, LibraryItemKind::Movie);
    assert_eq!(
        uuid::Uuid::parse_str(&delete_payload.item_id)?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(delete_payload.image_type, "primary");
    assert!(delete_payload.url.is_none());

    let deleted_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images/Primary"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(deleted_image_response.status(), StatusCode::NOT_FOUND);

    let deleted_artwork_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            format!(
                r#"
                query {{
                  primaryArtwork(itemId: "{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForItem(itemRef: "movie:{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForPlayable(playableRef: "movie:{movie_id}") {{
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
                "#
            ),
        ))
        .await;
    assert!(deleted_artwork_response.errors.is_empty());
    let deleted_artwork_json = deleted_artwork_response.data.into_json()?;
    let deleted_artwork = &deleted_artwork_json["primaryArtwork"];
    assert_eq!(deleted_artwork["itemKind"], "MOVIE");
    assert_eq!(
        uuid::Uuid::parse_str(deleted_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(deleted_artwork["imageType"], "primary");
    assert_eq!(deleted_artwork["status"], "MISSING");
    assert!(deleted_artwork["source"].is_null());
    assert!(deleted_artwork["url"].is_null());
    assert!(deleted_artwork["contentType"].is_null());
    assert!(deleted_artwork["contentLengthBytes"].is_null());

    let deleted_native_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uploaded_path)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        deleted_native_image_response.status(),
        StatusCode::NOT_FOUND
    );

    let native_artwork_path = format!("/artwork/items/{movie_id}/primary");
    let native_image_bytes = b"native-volt-artwork";
    let unauthenticated_native_upload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(native_artwork_path.as_str())
                .header(CONTENT_TYPE, "image/webp")
                .body(Body::from(native_image_bytes.as_slice()))?,
        )
        .await?;
    assert_eq!(
        unauthenticated_native_upload_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let mut native_upload_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        format!(
            r#"
            subscription {{
              primaryArtworkEvents(itemId: "{movie_id}") {{
                sequence
                occurredAtMs
                artwork {{
                  itemId
                  status
                  source
                  url
                  contentType
                  contentLengthBytes
                }}
              }}
            }}
            "#
        ),
    )));
    let native_upload_next = listen(async move { native_upload_stream.next().await }).await;

    let native_upload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(native_artwork_path.as_str())
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "image/webp")
                .body(Body::from(native_image_bytes.as_slice()))?,
        )
        .await?;
    assert_eq!(native_upload_response.status(), StatusCode::NO_CONTENT);

    let native_upload_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), native_upload_next)
            .await??
            .context("native primary artwork upload subscription event")?;
    assert!(native_upload_event_response.errors.is_empty());
    let native_upload_event_json = native_upload_event_response.data.into_json()?;
    let native_upload_event = &native_upload_event_json["primaryArtworkEvents"];
    let native_upload_sequence = native_upload_event["sequence"]
        .as_u64()
        .context("native primary artwork upload sequence")?;
    assert_eq!(native_upload_event["artwork"]["status"], "AVAILABLE");
    assert_eq!(native_upload_event["artwork"]["source"], "UPLOADED");
    assert_eq!(native_upload_event["artwork"]["contentType"], "image/webp");

    let native_upload_history_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PRIMARY_ARTWORK_EVENT_HISTORY_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "itemId": movie_id.as_str(),
                        "afterSequence": native_upload_sequence.saturating_sub(1),
                        "limit": 4,
                    }
                })),
            ),
        )
        .await;
    assert!(native_upload_history_response.errors.is_empty());
    let native_upload_history_json = native_upload_history_response.data.into_json()?;
    let native_upload_history = native_upload_history_json["primaryArtworkEventHistory"]
        .as_array()
        .context("primary artwork event history")?;
    assert_eq!(native_upload_history.len(), 1);
    assert_eq!(native_upload_history[0]["sequence"], native_upload_sequence);
    assert_eq!(native_upload_history[0]["artwork"]["status"], "AVAILABLE");
    assert_eq!(native_upload_history[0]["artwork"]["source"], "UPLOADED");
    assert_eq!(
        native_upload_history[0]["artwork"]["contentType"],
        "image/webp"
    );

    let shared_primary_artwork_response = schema
        .execute(
            graphql_request(&app, actor.clone(), LOAD_PRIMARY_ARTWORK_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "itemId": movie_id.as_str(),
                })),
            ),
        )
        .await;
    assert!(shared_primary_artwork_response.errors.is_empty());
    let shared_primary_artwork_json = shared_primary_artwork_response.data.into_json()?;
    let shared_primary_artwork = &shared_primary_artwork_json["primaryArtwork"];
    assert_eq!(shared_primary_artwork["status"], "AVAILABLE");
    assert_eq!(shared_primary_artwork["source"], "UPLOADED");
    assert_eq!(shared_primary_artwork["contentType"], "image/webp");

    let shared_item_artwork_response = schema
        .execute(
            graphql_request(&app, actor.clone(), LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "itemRef": format!("movie:{movie_id}"),
                })),
            ),
        )
        .await;
    assert!(shared_item_artwork_response.errors.is_empty());
    let shared_item_artwork_json = shared_item_artwork_response.data.into_json()?;
    let shared_item_artwork = &shared_item_artwork_json["primaryArtworkForItem"];
    assert_eq!(shared_item_artwork["status"], "AVAILABLE");
    assert_eq!(shared_item_artwork["source"], "UPLOADED");
    assert_eq!(shared_item_artwork["contentType"], "image/webp");

    let shared_playable_artwork_response = schema
        .execute(
            graphql_request(&app, actor.clone(), LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "playableRef": format!("movie:{movie_id}"),
                }))),
        )
        .await;
    assert!(shared_playable_artwork_response.errors.is_empty());
    let shared_playable_artwork_json = shared_playable_artwork_response.data.into_json()?;
    let shared_playable_artwork = &shared_playable_artwork_json["primaryArtworkForPlayable"];
    assert_eq!(shared_playable_artwork["status"], "AVAILABLE");
    assert_eq!(shared_playable_artwork["source"], "UPLOADED");
    assert_eq!(shared_playable_artwork["contentType"], "image/webp");

    let native_artwork_response = schema
        .execute(graphql_request(
            &app,
            actor.clone(),
            format!(
                r#"
                query {{
                  primaryArtwork(itemId: "{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForItem(itemRef: "movie:{movie_id}") {{
                    itemKind
                    itemId
                    imageType
                    status
                    source
                    url
                    contentType
                    contentLengthBytes
                  }}
                  primaryArtworkForPlayable(playableRef: "movie:{movie_id}") {{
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
                "#
            ),
        ))
        .await;
    assert!(native_artwork_response.errors.is_empty());
    let native_artwork_json = native_artwork_response.data.into_json()?;
    let native_artwork = &native_artwork_json["primaryArtwork"];
    let native_uploaded_path = native_artwork["url"]
        .as_str()
        .context("native uploaded artwork url")?;
    assert_eq!(native_artwork["status"], "AVAILABLE");
    assert_eq!(native_artwork["source"], "UPLOADED");
    assert!(native_uploaded_path.starts_with(&format!("/artwork/items/{movie_id}/primary?tag=")));
    assert_eq!(native_artwork["contentType"], "image/webp");
    assert_eq!(
        native_artwork["contentLengthBytes"].as_u64(),
        Some(u64::try_from(native_image_bytes.len())?)
    );
    let item_ref_artwork = &native_artwork_json["primaryArtworkForItem"];
    assert_eq!(item_ref_artwork["itemKind"], "MOVIE");
    assert_eq!(
        uuid::Uuid::parse_str(item_ref_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(item_ref_artwork["status"], "AVAILABLE");
    assert_eq!(item_ref_artwork["source"], "UPLOADED");
    assert_eq!(item_ref_artwork["url"], native_artwork["url"]);
    assert_eq!(item_ref_artwork["contentType"], "image/webp");
    assert_eq!(
        item_ref_artwork["contentLengthBytes"].as_u64(),
        Some(u64::try_from(native_image_bytes.len())?)
    );
    let playable_ref_artwork = &native_artwork_json["primaryArtworkForPlayable"];
    assert_eq!(playable_ref_artwork["itemKind"], "MOVIE");
    assert_eq!(
        uuid::Uuid::parse_str(playable_ref_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(playable_ref_artwork["status"], "AVAILABLE");
    assert_eq!(playable_ref_artwork["source"], "UPLOADED");
    assert_eq!(playable_ref_artwork["url"], native_artwork["url"]);
    assert_eq!(playable_ref_artwork["contentType"], "image/webp");
    assert_eq!(
        playable_ref_artwork["contentLengthBytes"].as_u64(),
        Some(u64::try_from(native_image_bytes.len())?)
    );

    let native_uploaded_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(native_uploaded_path)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(native_uploaded_image_response.status(), StatusCode::OK);
    assert_eq!(
        native_uploaded_image_response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/webp")
    );
    let native_uploaded_body =
        to_bytes(native_uploaded_image_response.into_body(), 64 * 1024).await?;
    assert_eq!(native_uploaded_body.as_ref(), native_image_bytes);

    let artwork_events = app.datastore().event_log_store().list_events().await?;
    let native_upload_event = artwork_events
        .last()
        .context("native primary artwork upload event")?;
    assert_eq!(native_upload_event.topic.0, PRIMARY_ARTWORK_UPDATED_TOPIC);
    let native_upload_payload: PrimaryArtworkUpdated =
        serde_json::from_value(native_upload_event.payload.clone())?;
    assert_eq!(native_upload_payload.item_kind, LibraryItemKind::Movie);
    assert_eq!(
        uuid::Uuid::parse_str(&native_upload_payload.item_id)?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(native_upload_payload.image_type, "primary");
    assert_eq!(
        native_upload_payload.url.as_deref(),
        Some(native_uploaded_path)
    );

    let mut graphql_clear_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "itemId": movie_id.as_str(),
            })),
        ),
    ));
    let graphql_clear_next = listen(async move { graphql_clear_stream.next().await }).await;

    let clear_artwork_response = schema
        .execute(
            graphql_request(&app, actor.clone(), CLEAR_PRIMARY_ARTWORK_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "itemId": movie_id.as_str(),
                })),
            ),
        )
        .await;
    assert!(clear_artwork_response.errors.is_empty());
    let clear_artwork_json = clear_artwork_response.data.into_json()?;
    let clear_artwork = &clear_artwork_json["clearPrimaryArtwork"];
    assert_eq!(
        uuid::Uuid::parse_str(clear_artwork["itemId"].as_str().unwrap_or_default())?,
        uuid::Uuid::parse_str(&movie_id)?
    );
    assert_eq!(clear_artwork["status"], "MISSING");
    assert!(clear_artwork["source"].is_null());
    assert!(clear_artwork["url"].is_null());
    assert!(clear_artwork["contentType"].is_null());
    assert!(clear_artwork["contentLengthBytes"].is_null());

    let graphql_clear_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), graphql_clear_next)
            .await??
            .context("graphql primary artwork clear subscription event")?;
    assert!(graphql_clear_event_response.errors.is_empty());
    let graphql_clear_event_json = graphql_clear_event_response.data.into_json()?;
    let graphql_clear_event = &graphql_clear_event_json["primaryArtworkEvents"];
    assert_eq!(graphql_clear_event["artwork"]["status"], "MISSING");
    assert!(graphql_clear_event["artwork"]["source"].is_null());
    assert!(graphql_clear_event["artwork"]["url"].is_null());

    let artwork_events = app.datastore().event_log_store().list_events().await?;
    let graphql_clear_event = artwork_events
        .last()
        .context("graphql primary artwork clear event")?;
    assert_eq!(graphql_clear_event.topic.0, PRIMARY_ARTWORK_UPDATED_TOPIC);
    let graphql_clear_payload: PrimaryArtworkUpdated =
        serde_json::from_value(graphql_clear_event.payload.clone())?;
    assert_eq!(graphql_clear_payload.item_kind, LibraryItemKind::Movie);
    assert!(graphql_clear_payload.url.is_none());

    let graphql_cleared_image_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(native_uploaded_path)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        graphql_cleared_image_response.status(),
        StatusCode::NOT_FOUND
    );

    let native_reupload_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(native_artwork_path.as_str())
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "image/webp")
                .body(Body::from(native_image_bytes.as_slice()))?,
        )
        .await?;
    assert_eq!(native_reupload_response.status(), StatusCode::NO_CONTENT);

    let mut native_delete_stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        format!(
            r#"
            subscription {{
              primaryArtworkEvents(itemId: "{movie_id}") {{
                sequence
                occurredAtMs
                artwork {{
                  itemId
                  status
                  source
                  url
                  contentType
                  contentLengthBytes
                }}
              }}
            }}
            "#
        ),
    )));
    let native_delete_next = listen(async move { native_delete_stream.next().await }).await;

    let native_delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(native_artwork_path.as_str())
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(native_delete_response.status(), StatusCode::NO_CONTENT);

    let native_delete_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), native_delete_next)
            .await??
            .context("native primary artwork delete subscription event")?;
    assert!(native_delete_event_response.errors.is_empty());
    let native_delete_event_json = native_delete_event_response.data.into_json()?;
    let native_delete_event = &native_delete_event_json["primaryArtworkEvents"];
    assert_eq!(native_delete_event["artwork"]["status"], "MISSING");
    assert!(native_delete_event["artwork"]["source"].is_null());
    assert!(native_delete_event["artwork"]["url"].is_null());

    let artwork_events = app.datastore().event_log_store().list_events().await?;
    let native_delete_event = artwork_events
        .last()
        .context("native primary artwork delete event")?;
    assert_eq!(native_delete_event.topic.0, PRIMARY_ARTWORK_UPDATED_TOPIC);
    let native_delete_payload: PrimaryArtworkUpdated =
        serde_json::from_value(native_delete_event.payload.clone())?;
    assert_eq!(native_delete_payload.item_kind, LibraryItemKind::Movie);
    assert!(native_delete_payload.url.is_none());

    let unsupported_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Images/Backdrop"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unsupported_response.status(), StatusCode::NOT_FOUND);

    let bad_id_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/not-a-uuid/Images/Primary")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_id_response.status(), StatusCode::BAD_REQUEST);

    let bad_info_id_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/not-a-uuid/Images")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_info_id_response.status(), StatusCode::BAD_REQUEST);

    let unknown_info_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{}/Images", uuid::Uuid::now_v7()))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unknown_info_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

fn assert_primary_image_info(images: &Value, expected_url: &str) -> Result<()> {
    let image_array = images.as_array().context("image info array")?;
    assert_eq!(image_array.len(), 1);
    let image = image_array.first().context("primary image info")?;
    assert_eq!(image["ImageType"].as_str(), Some("Primary"));
    assert!(image["ImageIndex"].is_null());
    assert_eq!(image["Path"].as_str(), Some(expected_url));
    assert_eq!(image["Size"].as_u64(), Some(0));
    assert!(
        image["ImageTag"]
            .as_str()
            .filter(|tag| !tag.is_empty())
            .is_some()
    );
    assert!(image["BlurHash"].is_null());
    assert!(image["Width"].is_null());
    assert!(image["Height"].is_null());
    Ok(())
}

fn item_id_by_name(items: &Value, name: &str) -> Result<String> {
    items["Items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item["Name"].as_str() == Some(name))
        })
        .and_then(|item| item["Id"].as_str())
        .map(str::to_string)
        .with_context(|| format!("item id for {name}"))
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn posters_should_open_for_apps_that_send_no_token() -> Result<()> {
    let temp = tempdir()?;
    let config = test_config(temp.path());
    let key = "a".repeat(64);
    let cached = volt_server_core::metadata::artwork_cache::ArtworkCache::root(&config)
        .join(&key)
        .join("poster.webp");
    std::fs::create_dir_all(cached.parent().context("artwork folder")?)?;
    std::fs::write(&cached, b"poster bytes")?;

    let app = Arc::new(App::new(config)?);
    let token = owner_access_token(&app, "images-no-token")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let library_path = temp.path().join("media");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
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
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .context("movie candidate after scan")?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    let mut metadata = enriched_movie_metadata();
    metadata.poster_url = Some(format!("/artwork/cache/{key}/poster.webp"));
    repository.resolve_movie_candidate(candidate.id, &metadata)?;

    // A Jellyfin app is not an approved VOLT client, so the router is used as it is.
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4604,
    ))));
    let get = |uri: String, token: Option<&str>| {
        let mut request = Request::builder().uri(uri);
        if let Some(token) = token {
            request = request.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        let router = router.clone();
        async move { anyhow::Ok(router.oneshot(request.body(Body::empty())?).await?) }
    };

    let listing = get(format!("/Items?ParentId={}", root.id), Some(&token)).await?;
    assert_eq!(listing.status(), StatusCode::OK);
    let listing: Value = serde_json::from_slice(&to_bytes(listing.into_body(), 64 * 1024).await?)?;
    let item = &listing["Items"][0];
    let id = item["Id"].as_str().context("item id")?;
    let tag = item["ImageTags"]["Primary"].as_str().context("poster tag")?;

    for (query, token) in [(format!("?tag={tag}"), None), (String::new(), Some(token.as_str()))] {
        let picture = get(format!("/Items/{id}/Images/Primary{query}"), token).await?;
        assert_eq!(picture.status(), StatusCode::OK, "{query}");
        let bytes = to_bytes(picture.into_body(), 64 * 1024).await?;
        assert_eq!(bytes.as_ref(), b"poster bytes");
    }
    for query in ["", "?tag=0000000000000000"] {
        let picture = get(format!("/Items/{id}/Images/Primary{query}"), None).await?;
        assert_eq!(picture.status(), StatusCode::UNAUTHORIZED, "{query}");
    }
    Ok(())
}
