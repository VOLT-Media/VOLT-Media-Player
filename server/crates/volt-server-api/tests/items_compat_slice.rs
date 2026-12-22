use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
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

fn assert_default_base_item_dto_fields(item: &Value) {
    let item = item.as_object().expect("item should be an object");
    for field in [
        "OriginalTitle",
        "Etag",
        "SourceType",
        "PlaylistItemId",
        "DateCreated",
        "DateLastMediaAdded",
        "ExtraType",
        "AirsBeforeSeasonNumber",
        "AirsAfterSeasonNumber",
        "AirsBeforeEpisodeNumber",
        "CanDelete",
        "CanDownload",
        "HasLyrics",
        "HasSubtitles",
        "PreferredMetadataLanguage",
        "PreferredMetadataCountryCode",
        "Container",
        "ForcedSortName",
        "Video3DFormat",
        "PremiereDate",
        "CriticRating",
        "EnableMediaSourceDisplay",
        "OfficialRating",
        "CustomRating",
        "ChannelId",
        "ChannelName",
        "CommunityRating",
        "CumulativeRunTimeTicks",
        "PlayAccess",
        "AspectRatio",
        "IsPlaceHolder",
        "Number",
        "ChannelNumber",
        "IndexNumberEnd",
        "IsHD",
        "ParentLogoItemId",
        "ParentBackdropItemId",
        "LocalTrailerCount",
        "SpecialFeatureCount",
        "DisplayPreferencesId",
        "Status",
        "AirTime",
        "PrimaryImageAspectRatio",
        "Album",
        "DisplayOrder",
        "AlbumId",
        "AlbumPrimaryImageTag",
        "SeriesPrimaryImageTag",
        "AlbumArtist",
        "SeasonName",
        "VideoType",
        "PartCount",
        "MediaSourceCount",
        "ParentLogoImageTag",
        "ParentArtItemId",
        "ParentArtImageTag",
        "SeriesThumbImageTag",
        "SeriesStudio",
        "ParentThumbItemId",
        "ParentThumbImageTag",
        "ParentPrimaryImageItemId",
        "ParentPrimaryImageTag",
        "LocationType",
        "IsoType",
    ] {
        let Some(value) = item.get(field) else {
            panic!("missing {field}");
        };
        assert!(value.is_null(), "{field} should be null");
    }

    for field in [
        "ExternalUrls",
        "ProductionLocations",
        "Taglines",
        "Genres",
        "RemoteTrailers",
        "People",
        "Studios",
        "GenreItems",
        "ParentBackdropImageTags",
        "AirDays",
        "Tags",
        "Artists",
        "ArtistItems",
        "AlbumArtists",
        "MediaStreams",
        "ScreenshotImageTags",
        "Chapters",
        "LockedFields",
    ] {
        let Some(value) = item.get(field) else {
            panic!("missing {field}");
        };
        assert_eq!(value.as_array().map(Vec::len), Some(0), "{field}");
    }

    for field in ["ImageBlurHashes", "Trickplay"] {
        let Some(value) = item.get(field) else {
            panic!("missing {field}");
        };
        assert!(
            value.as_object().is_some_and(|map| map.is_empty()),
            "{field}"
        );
    }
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
        chapters: vec![volt_model::library::MediaChapter {
            title: Some("Cold Open".to_string()),
            start_position_ms: 0,
            end_position_ms: Some(90_000),
        }],
    }
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn assert_jellyfin_guid(value: &str) {
    assert_eq!(value.len(), 32, "expected compact Jellyfin GUID: {value}");
    assert!(
        value.chars().all(|ch| ch.is_ascii_hexdigit()),
        "expected compact Jellyfin GUID: {value}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn items_compat_routes_should_browse_user_library_items() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        items_compat_routes_case(config, "items-compat", expected_engine).await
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
        eprintln!("skipping PostgreSQL items compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_items_compat_{}", uuid::Uuid::now_v7().simple());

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

async fn items_compat_routes_case(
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
    let library_path = temp.path().join("movies");
    let arrival_relative_path = "Arrival (2016).mp4";
    let arrival_file_path = library_path.join(arrival_relative_path);
    create_media_file(&library_path, arrival_relative_path, b"arrival bytes")?;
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
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let root_id = jellyfin_guid_string(root.id);
    assert_jellyfin_guid(&root_id);
    let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(std::net::SocketAddr::from(
        ([127, 0, 0, 1], 4601),
    )));

    let unauth_root_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/Root")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_root_response.status(), StatusCode::UNAUTHORIZED);

    let root_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/Root?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(root_response.status(), StatusCode::OK);
    let root_body = to_bytes(root_response.into_body(), 64 * 1024).await?;
    let root_item: Value = serde_json::from_slice(&root_body)?;
    assert_eq!(root_item["Name"].as_str(), Some("Root"));
    assert_eq!(root_item["Type"].as_str(), Some("Folder"));
    assert_eq!(root_item["IsFolder"], true);
    let root_server_id = root_item["ServerId"]
        .as_str()
        .expect("root server id")
        .to_string();
    assert!(!root_server_id.is_empty());
    assert_eq!(root_item["Id"].as_str(), Some(root_server_id.as_str()));
    assert_eq!(root_item["SortName"].as_str(), Some("Root"));
    assert_eq!(root_item["UserData"]["Played"], false);
    assert_default_base_item_dto_fields(&root_item);

    let legacy_root_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/Root"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_root_response.status(), StatusCode::OK);
    let legacy_root_body = to_bytes(legacy_root_response.into_body(), 64 * 1024).await?;
    let legacy_root_item: Value = serde_json::from_slice(&legacy_root_body)?;
    assert_eq!(legacy_root_item["Name"].as_str(), Some("Root"));
    assert_eq!(legacy_root_item["Type"].as_str(), Some("Folder"));
    assert_eq!(legacy_root_item["IsFolder"], true);
    assert_eq!(
        legacy_root_item["ServerId"].as_str(),
        Some(root_server_id.as_str())
    );
    assert_eq!(
        legacy_root_item["Id"].as_str(),
        Some(root_server_id.as_str())
    );

    let root_children_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(root_children_response.status(), StatusCode::OK);
    let root_children_body = to_bytes(root_children_response.into_body(), 64 * 1024).await?;
    let root_children: Value = serde_json::from_slice(&root_children_body)?;
    assert_eq!(root_children["TotalRecordCount"], 1);
    assert_eq!(root_children["Items"][0]["Name"].as_str(), Some("Films"));
    assert_eq!(
        root_children["Items"][0]["Id"].as_str(),
        Some(root_id.as_str())
    );
    assert_eq!(
        root_children["Items"][0]["Type"].as_str(),
        Some("CollectionFolder")
    );
    assert_eq!(
        root_children["Items"][0]["CollectionType"].as_str(),
        Some("movies")
    );

    let child_items_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Users/{user_id}/Items?ParentId={root_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(child_items_response.status(), StatusCode::OK);
    let child_items_body = to_bytes(child_items_response.into_body(), 64 * 1024).await?;
    let child_items: Value = serde_json::from_slice(&child_items_body)?;
    assert_eq!(child_items["TotalRecordCount"], 1);
    assert_eq!(child_items["Items"][0]["Name"].as_str(), Some("Arrival"));
    assert_eq!(child_items["Items"][0]["Type"].as_str(), Some("Movie"));
    assert_eq!(child_items["Items"][0]["MediaType"].as_str(), Some("Video"));
    assert_eq!(
        child_items["Items"][0]["ParentId"].as_str(),
        Some(root_id.as_str())
    );
    assert_eq!(child_items["Items"][0]["ProductionYear"], 2016);
    assert_eq!(child_items["Items"][0]["RunTimeTicks"], 900_000_000);
    assert!(
        child_items["Items"][0]["ProviderIds"]["VoltRef"]
            .as_str()
            .is_some_and(|value| value.starts_with("movie:"))
    );
    assert_eq!(child_items["Items"][0]["UserData"]["Played"], false);
    let movie_id = child_items["Items"][0]["Id"]
        .as_str()
        .expect("movie id")
        .to_string();
    assert_jellyfin_guid(&movie_id);

    let unauth_metadata_editor_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/MetadataEditor"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauth_metadata_editor_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let missing_metadata_editor_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/00000000-0000-0000-0000-000000000000/MetadataEditor")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_metadata_editor_response.status(),
        StatusCode::NOT_FOUND
    );

    let metadata_editor_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/MetadataEditor"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(metadata_editor_response.status(), StatusCode::OK);
    let metadata_editor_body = to_bytes(metadata_editor_response.into_body(), 256 * 1024).await?;
    let metadata_editor: Value = serde_json::from_slice(&metadata_editor_body)?;
    assert!(
        metadata_editor["ParentalRatingOptions"]
            .as_array()
            .is_some_and(|ratings| ratings
                .iter()
                .any(|rating| rating["Name"].as_str() == Some("PG-13")))
    );
    assert!(
        metadata_editor["Countries"]
            .as_array()
            .is_some_and(|countries| countries
                .iter()
                .any(|country| country["Name"].as_str() == Some("US")
                    && country["DisplayName"].as_str() == Some("United States")))
    );
    let english_culture = metadata_editor["Cultures"]
        .as_array()
        .and_then(|cultures| {
            cultures
                .iter()
                .find(|culture| culture["Name"].as_str() == Some("English"))
        })
        .context("English culture row should be present")?;
    assert_eq!(
        english_culture["TwoLetterISOLanguageName"].as_str(),
        Some("en")
    );
    assert_eq!(
        metadata_editor["ExternalIdInfos"][1]["Name"].as_str(),
        Some("TheMovieDb")
    );
    assert_eq!(
        metadata_editor["ExternalIdInfos"][1]["Key"].as_str(),
        Some("tmdb")
    );
    assert_eq!(
        metadata_editor["ExternalIdInfos"][1]["Type"].as_str(),
        Some("Movie")
    );
    assert!(metadata_editor["ContentType"].is_null());
    let content_type_options = metadata_editor["ContentTypeOptions"]
        .as_array()
        .context("metadata editor content type options")?;
    assert_eq!(content_type_options.len(), 3);
    assert!(content_type_options.iter().any(|option| {
        option["Name"].as_str() == Some("Inherit") && option["Value"].as_str() == Some("")
    }));
    assert!(content_type_options.iter().any(|option| {
        option["Name"].as_str() == Some("Movies") && option["Value"].as_str() == Some("movies")
    }));
    assert!(content_type_options.iter().any(|option| {
        option["Name"].as_str() == Some("Shows") && option["Value"].as_str() == Some("tvshows")
    }));

    let update_content_type_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{movie_id}/ContentType?contentType=movies"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        update_content_type_response.status(),
        StatusCode::NO_CONTENT
    );
    let updated_metadata_editor_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/MetadataEditor"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(updated_metadata_editor_response.status(), StatusCode::OK);
    let updated_metadata_editor_body =
        to_bytes(updated_metadata_editor_response.into_body(), 256 * 1024).await?;
    let updated_metadata_editor: Value = serde_json::from_slice(&updated_metadata_editor_body)?;
    assert_eq!(
        updated_metadata_editor["ContentType"].as_str(),
        Some("movies")
    );
    assert_eq!(
        updated_metadata_editor["ContentTypeOptions"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );

    let unauth_instant_mix_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/InstantMix"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauth_instant_mix_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let missing_instant_mix_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/00000000-0000-0000-0000-000000000000/InstantMix?UserId={user_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_instant_mix_response.status(), StatusCode::NOT_FOUND);

    let instant_mix_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/InstantMix?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(instant_mix_response.status(), StatusCode::OK);
    let instant_mix_body = to_bytes(instant_mix_response.into_body(), 64 * 1024).await?;
    let instant_mix: Value = serde_json::from_slice(&instant_mix_body)?;
    assert_eq!(instant_mix["TotalRecordCount"], 0);
    assert_eq!(instant_mix["StartIndex"], 0);
    assert_eq!(instant_mix["Items"].as_array().map(Vec::len), Some(0));

    for uri in [
        format!("/Songs/{movie_id}/InstantMix?UserId={user_id}"),
        format!("/Artists/InstantMix?Id={movie_id}&UserId={user_id}"),
        format!("/MusicGenres/InstantMix?Id={movie_id}&UserId={user_id}"),
        format!("/MusicGenres/Science%20Fiction/InstantMix?UserId={user_id}"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let result: Value = serde_json::from_slice(&body)?;
        assert_eq!(result["TotalRecordCount"], 0);
        assert_eq!(result["Items"].as_array().map(Vec::len), Some(0));
    }

    let missing_query_id_instant_mix_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Artists/InstantMix?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_query_id_instant_mix_response.status(),
        StatusCode::BAD_REQUEST
    );

    for name in ["Bravo%20Set", "Alpha%20Set"] {
        let create_collection_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/Collections?Name={name}&Ids={movie_id}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(create_collection_response.status(), StatusCode::OK);
    }

    let collections_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/{movie_id}/Collections?UserId={user_id}&StartIndex=1&Limit=1"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(collections_response.status(), StatusCode::OK);
    let collections_body = to_bytes(collections_response.into_body(), 64 * 1024).await?;
    let collections: Value = serde_json::from_slice(&collections_body)?;
    assert_eq!(collections["TotalRecordCount"], 2);
    assert_eq!(collections["StartIndex"], 1);
    assert_eq!(collections["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(collections["Items"][0]["Name"].as_str(), Some("Bravo Set"));
    assert_eq!(collections["Items"][0]["Type"].as_str(), Some("BoxSet"));
    assert_eq!(collections["Items"][0]["IsFolder"], true);
    assert_eq!(collections["Items"][0]["ChildCount"], 1);
    assert_eq!(collections["Items"][0]["UserData"]["Played"], false);

    let library_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{root_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(library_detail_response.status(), StatusCode::OK);
    let library_detail_body = to_bytes(library_detail_response.into_body(), 64 * 1024).await?;
    let library_detail: Value = serde_json::from_slice(&library_detail_body)?;
    assert_eq!(library_detail["Name"].as_str(), Some("Films"));
    assert_eq!(library_detail["Type"].as_str(), Some("CollectionFolder"));

    let item_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(item_detail_response.status(), StatusCode::OK);
    let item_detail_body = to_bytes(item_detail_response.into_body(), 64 * 1024).await?;
    let item_detail: Value = serde_json::from_slice(&item_detail_body)?;
    assert_eq!(item_detail["Name"].as_str(), Some("Arrival"));
    assert_eq!(item_detail["Id"].as_str(), Some(movie_id.as_str()));
    assert_eq!(item_detail["Type"].as_str(), Some("Movie"));
    assert_eq!(item_detail["MediaType"].as_str(), Some("Video"));
    assert_eq!(item_detail["ParentId"].as_str(), Some(root_id.as_str()));
    assert_eq!(
        item_detail["ProviderIds"]["VoltTitleSlug"].as_str(),
        Some("arrival")
    );
    assert_eq!(item_detail["RunTimeTicks"], 900_000_000);
    assert_eq!(item_detail["UserData"]["PlaybackPositionTicks"], 0);

    let position_body = serde_json::to_vec(&serde_json::json!({
        "PlaybackPositionTicks": 600_000_000_u64
    }))?;
    let update_position_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/UserItems/{movie_id}/UserData?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(position_body))?,
        )
        .await?;
    assert_eq!(update_position_response.status(), StatusCode::OK);

    let updated_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(updated_detail_response.status(), StatusCode::OK);
    let updated_detail_body = to_bytes(updated_detail_response.into_body(), 64 * 1024).await?;
    let updated_detail: Value = serde_json::from_slice(&updated_detail_body)?;
    assert_eq!(
        updated_detail["UserData"]["PlaybackPositionTicks"],
        600_000_000_u64
    );

    let updated_child_items_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Users/{user_id}/Items?ParentId={root_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(updated_child_items_response.status(), StatusCode::OK);
    let updated_child_items_body =
        to_bytes(updated_child_items_response.into_body(), 64 * 1024).await?;
    let updated_child_items: Value = serde_json::from_slice(&updated_child_items_body)?;
    assert_eq!(
        updated_child_items["Items"][0]["UserData"]["PlaybackPositionTicks"],
        600_000_000_u64
    );

    let legacy_item_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/{movie_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_item_detail_response.status(), StatusCode::OK);

    let series_library_path = temp.path().join("tv");
    let episode_relative_path = "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv";
    let episode_file_path = series_library_path.join(episode_relative_path);
    let second_episode_relative_path = "Station Eleven/Season 01/S01E03 - Hurricane.mkv";
    let second_episode_file_path = series_library_path.join(second_episode_relative_path);
    create_media_file(
        &series_library_path,
        episode_relative_path,
        b"episode video bytes",
    )?;
    create_media_file(
        &series_library_path,
        second_episode_relative_path,
        b"second episode video bytes",
    )?;
    let series_root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Shows".to_string(),
            path: series_library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, series_root.id)?;
    for candidate in app.library_ingest_candidates(&actor, Some(series_root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let series_root_id = jellyfin_guid_string(series_root.id);
    assert_jellyfin_guid(&series_root_id);

    let series_items_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Users/{user_id}/Items?ParentId={series_root_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_items_response.status(), StatusCode::OK);
    let series_items_body = to_bytes(series_items_response.into_body(), 64 * 1024).await?;
    let series_items: Value = serde_json::from_slice(&series_items_body)?;
    assert_eq!(series_items["TotalRecordCount"], 1);
    assert_eq!(
        series_items["Items"][0]["Name"].as_str(),
        Some("Station Eleven")
    );
    assert_eq!(series_items["Items"][0]["Type"].as_str(), Some("Series"));
    let series_id = series_items["Items"][0]["Id"]
        .as_str()
        .expect("series id")
        .to_string();
    assert_jellyfin_guid(&series_id);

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
    assert_eq!(seasons["Items"][0]["Type"].as_str(), Some("Season"));
    let season_id = seasons["Items"][0]["Id"]
        .as_str()
        .expect("season id")
        .to_string();
    assert_jellyfin_guid(&season_id);

    let episodes_response = router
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
    assert_eq!(episodes_response.status(), StatusCode::OK);
    let episodes_body = to_bytes(episodes_response.into_body(), 64 * 1024).await?;
    let episodes: Value = serde_json::from_slice(&episodes_body)?;
    assert_eq!(episodes["TotalRecordCount"], 2);
    assert_eq!(episodes["Items"][0]["Type"].as_str(), Some("Episode"));
    let episode_id = episodes["Items"][0]["Id"]
        .as_str()
        .expect("episode id")
        .to_string();
    assert_jellyfin_guid(&episode_id);
    let second_episode_id = episodes["Items"][1]["Id"]
        .as_str()
        .expect("second episode id")
        .to_string();
    assert_jellyfin_guid(&second_episode_id);

    let season_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{season_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(season_detail_response.status(), StatusCode::OK);
    let season_detail_body = to_bytes(season_detail_response.into_body(), 64 * 1024).await?;
    let season_detail: Value = serde_json::from_slice(&season_detail_body)?;
    assert_eq!(season_detail["Id"].as_str(), Some(season_id.as_str()));
    assert_eq!(season_detail["Type"].as_str(), Some("Season"));
    assert_eq!(season_detail["ParentId"].as_str(), Some(series_id.as_str()));
    assert_eq!(season_detail["SeriesId"].as_str(), Some(series_id.as_str()));
    assert_eq!(season_detail["SeriesName"].as_str(), Some("Station Eleven"));
    assert_eq!(season_detail["IndexNumber"], 1);
    assert_eq!(season_detail["ChildCount"], 2);

    let episode_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{episode_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(episode_detail_response.status(), StatusCode::OK);
    let episode_detail_body = to_bytes(episode_detail_response.into_body(), 64 * 1024).await?;
    let episode_detail: Value = serde_json::from_slice(&episode_detail_body)?;
    assert_eq!(episode_detail["Id"].as_str(), Some(episode_id.as_str()));
    assert_eq!(episode_detail["Type"].as_str(), Some("Episode"));
    assert_eq!(episode_detail["MediaType"].as_str(), Some("Video"));
    assert_eq!(
        episode_detail["ParentId"].as_str(),
        Some(season_id.as_str())
    );
    assert_eq!(
        episode_detail["SeasonId"].as_str(),
        Some(season_id.as_str())
    );
    assert_eq!(
        episode_detail["SeriesId"].as_str(),
        Some(series_id.as_str())
    );
    assert_eq!(
        episode_detail["SeriesName"].as_str(),
        Some("Station Eleven")
    );
    assert_eq!(episode_detail["IndexNumber"], 2);
    assert_eq!(episode_detail["ParentIndexNumber"], 1);
    assert_eq!(episode_detail["RunTimeTicks"], 900_000_000);
    assert!(
        episode_detail["ProviderIds"]["VoltPlayableRef"]
            .as_str()
            .is_some()
    );

    let intros_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/Intros?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(intros_response.status(), StatusCode::OK);
    let intros_body = to_bytes(intros_response.into_body(), 64 * 1024).await?;
    let intros: Value = serde_json::from_slice(&intros_body)?;
    assert_eq!(intros["TotalRecordCount"], 0);
    assert_eq!(intros["Items"].as_array().map(Vec::len), Some(0));

    let legacy_intros_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/{movie_id}/Intros"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_intros_response.status(), StatusCode::OK);

    for uri in [
        format!("/Items/{movie_id}/LocalTrailers?UserId={user_id}"),
        format!("/Users/{user_id}/Items/{movie_id}/LocalTrailers"),
        format!("/Items/{movie_id}/SpecialFeatures?UserId={user_id}"),
        format!("/Users/{user_id}/Items/{movie_id}/SpecialFeatures"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let items: Value = serde_json::from_slice(&body)?;
        assert_eq!(items.as_array().map(Vec::len), Some(0));
    }

    for uri in [
        format!("/Items/{movie_id}/ThemeSongs?UserId={user_id}"),
        format!("/Items/{movie_id}/ThemeVideos?UserId={user_id}"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let theme: Value = serde_json::from_slice(&body)?;
        assert_eq!(theme["OwnerId"].as_str(), Some(movie_id.as_str()));
        assert_eq!(theme["TotalRecordCount"], 0);
        assert_eq!(theme["StartIndex"], 0);
        assert_eq!(theme["Items"].as_array().map(Vec::len), Some(0));
    }

    let theme_media_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}/ThemeMedia?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(theme_media_response.status(), StatusCode::OK);
    let theme_media_body = to_bytes(theme_media_response.into_body(), 64 * 1024).await?;
    let theme_media: Value = serde_json::from_slice(&theme_media_body)?;
    for key in ["ThemeSongsResult", "ThemeVideosResult"] {
        assert_eq!(
            theme_media[key]["OwnerId"].as_str(),
            Some(movie_id.as_str())
        );
        assert_eq!(theme_media[key]["TotalRecordCount"], 0);
        assert_eq!(theme_media[key]["StartIndex"], 0);
        assert_eq!(theme_media[key]["Items"].as_array().map(Vec::len), Some(0));
    }
    assert_eq!(
        theme_media["SoundtrackSongsResult"]["OwnerId"].as_str(),
        Some("00000000-0000-0000-0000-000000000000")
    );
    assert_eq!(theme_media["SoundtrackSongsResult"]["TotalRecordCount"], 0);
    assert_eq!(theme_media["SoundtrackSongsResult"]["StartIndex"], 0);
    assert_eq!(
        theme_media["SoundtrackSongsResult"]["Items"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    let missing_theme_item_id = uuid::Uuid::now_v7();
    for uri in [
        format!("/Items/{missing_theme_item_id}/ThemeSongs?UserId={user_id}"),
        format!("/Items/{missing_theme_item_id}/ThemeVideos?UserId={user_id}"),
        format!("/Items/{missing_theme_item_id}/ThemeMedia?UserId={user_id}"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    let library_similar_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/{root_id}/Similar?UserId={user_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(library_similar_response.status(), StatusCode::OK);
    let library_similar_body = to_bytes(library_similar_response.into_body(), 64 * 1024).await?;
    let library_similar: Value = serde_json::from_slice(&library_similar_body)?;
    assert_eq!(library_similar["TotalRecordCount"], 1);
    assert_eq!(
        library_similar["Items"][0]["Id"].as_str(),
        Some(movie_id.as_str())
    );

    let movie_similar_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Movies/{movie_id}/Similar?UserId={user_id}&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(movie_similar_response.status(), StatusCode::OK);
    let movie_similar_body = to_bytes(movie_similar_response.into_body(), 64 * 1024).await?;
    let movie_similar: Value = serde_json::from_slice(&movie_similar_body)?;
    assert_eq!(movie_similar["TotalRecordCount"], 0);
    assert_eq!(movie_similar["Items"].as_array().map(Vec::len), Some(0));

    let bad_item_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/not-a-uuid?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_item_response.status(), StatusCode::BAD_REQUEST);

    let search_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}&SearchTerm=arrival"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(search_response.status(), StatusCode::OK);
    let search_body = to_bytes(search_response.into_body(), 64 * 1024).await?;
    let search: Value = serde_json::from_slice(&search_body)?;
    assert_eq!(search["TotalRecordCount"], 1);
    assert_eq!(search["Items"][0]["Name"].as_str(), Some("Arrival"));

    let recursive_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}&Recursive=true"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(recursive_response.status(), StatusCode::OK);
    let recursive_body = to_bytes(recursive_response.into_body(), 64 * 1024).await?;
    let recursive: Value = serde_json::from_slice(&recursive_body)?;
    assert_eq!(recursive["TotalRecordCount"], 2);
    let recursive_items = recursive["Items"].as_array().expect("recursive items");
    assert!(
        recursive_items
            .iter()
            .any(|item| item["Name"].as_str() == Some("Arrival"))
    );
    assert!(
        recursive_items
            .iter()
            .any(|item| item["Name"].as_str() == Some("Station Eleven"))
    );

    let latest_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/Latest?UserId={user_id}&Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(latest_response.status(), StatusCode::OK);
    let latest_body = to_bytes(latest_response.into_body(), 64 * 1024).await?;
    let latest: Value = serde_json::from_slice(&latest_body)?;
    let latest_items = latest.as_array().expect("latest items");
    assert_eq!(latest_items.len(), 2);
    let latest_movie = latest_items
        .iter()
        .find(|item| item["Id"].as_str() == Some(movie_id.as_str()))
        .expect("latest movie");
    assert_eq!(latest_movie["Name"].as_str(), Some("Arrival"));
    assert_eq!(latest_movie["ParentId"].as_str(), Some(root_id.as_str()));
    assert!(
        latest_items
            .iter()
            .any(|item| item["Name"].as_str() == Some("Station Eleven"))
    );

    let paged_latest_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Items/Latest?UserId={user_id}&StartIndex=1&Limit=10"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(paged_latest_response.status(), StatusCode::OK);
    let paged_latest_body = to_bytes(paged_latest_response.into_body(), 64 * 1024).await?;
    let paged_latest: Value = serde_json::from_slice(&paged_latest_body)?;
    assert_eq!(paged_latest.as_array().map(Vec::len), Some(1));

    let legacy_latest_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/Latest?Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_latest_response.status(), StatusCode::OK);
    let legacy_latest_body = to_bytes(legacy_latest_response.into_body(), 64 * 1024).await?;
    let legacy_latest: Value = serde_json::from_slice(&legacy_latest_body)?;
    assert!(
        legacy_latest
            .as_array()
            .expect("legacy latest items")
            .iter()
            .any(|item| item["Name"].as_str() == Some("Arrival"))
    );

    let counts_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/Counts?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(counts_response.status(), StatusCode::OK);
    let counts_body = to_bytes(counts_response.into_body(), 64 * 1024).await?;
    let counts: Value = serde_json::from_slice(&counts_body)?;
    assert_eq!(counts["MovieCount"], 1);
    assert_eq!(counts["SeriesCount"], 1);
    assert_eq!(counts["EpisodeCount"], 2);
    assert_eq!(counts["ItemCount"], 4);

    let favorite_episode_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/UserFavoriteItems/{episode_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(favorite_episode_response.status(), StatusCode::OK);

    let favorite_counts_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/Counts?UserId={user_id}&IsFavorite=true"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(favorite_counts_response.status(), StatusCode::OK);
    let favorite_counts_body = to_bytes(favorite_counts_response.into_body(), 64 * 1024).await?;
    let favorite_counts: Value = serde_json::from_slice(&favorite_counts_body)?;
    assert_eq!(favorite_counts["MovieCount"], 0);
    assert_eq!(favorite_counts["SeriesCount"], 0);
    assert_eq!(favorite_counts["EpisodeCount"], 1);
    assert_eq!(favorite_counts["ItemCount"], 1);

    let nonfavorite_counts_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/Counts?UserId={user_id}&IsFavorite=false"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(nonfavorite_counts_response.status(), StatusCode::OK);
    let nonfavorite_counts_body =
        to_bytes(nonfavorite_counts_response.into_body(), 64 * 1024).await?;
    let nonfavorite_counts: Value = serde_json::from_slice(&nonfavorite_counts_body)?;
    assert_eq!(nonfavorite_counts["MovieCount"], 1);
    assert_eq!(nonfavorite_counts["SeriesCount"], 1);
    assert_eq!(nonfavorite_counts["EpisodeCount"], 1);
    assert_eq!(nonfavorite_counts["ItemCount"], 3);

    let resume_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserItems/Resume?UserId={user_id}&Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(resume_response.status(), StatusCode::OK);
    let resume_body = to_bytes(resume_response.into_body(), 64 * 1024).await?;
    let resume: Value = serde_json::from_slice(&resume_body)?;
    assert_eq!(resume["TotalRecordCount"], 1);
    assert_eq!(resume["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(resume["Items"][0]["Id"].as_str(), Some(movie_id.as_str()));
    assert_eq!(
        resume["Items"][0]["UserData"]["PlaybackPositionTicks"],
        600_000_000_u64
    );

    let legacy_resume_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/Resume?Limit=10"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_resume_response.status(), StatusCode::OK);

    let unauth_delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Items/{movie_id}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_delete_response.status(), StatusCode::UNAUTHORIZED);

    let delete_movie_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Items/{movie_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_movie_response.status(), StatusCode::NO_CONTENT);
    assert!(!arrival_file_path.exists());

    let deleted_movie_detail_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{movie_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        deleted_movie_detail_response.status(),
        StatusCode::NOT_FOUND
    );

    let delete_episode_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Items?Ids={episode_id}&Ids={second_episode_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_episode_response.status(), StatusCode::NO_CONTENT);
    assert!(!episode_file_path.exists());
    assert!(!second_episode_file_path.exists());

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
