use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::identity::ids::LibraryId;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

mod support;

use support::{jellyfin_guid_string, owner_access_token, run_datastore_case};

fn viewer_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

#[tokio::test]
async fn library_compat_routes_should_report_configured_roots() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        library_compat_routes_case(config, expected_engine).await
    })
    .await
}

#[tokio::test]
async fn user_views_should_filter_by_preset_views() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "user-views-preset")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let movies_path = root.join("movies");
        let series_path = root.join("series");
        std::fs::create_dir_all(&movies_path)?;
        std::fs::create_dir_all(&series_path)?;
        let movies = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: movies_path.display().to_string(),
                collection_type: Some("movies".to_string()),
            },
        )?;
        let series = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: series_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;

        let user_id = actor.user_id().context("authenticated user")?;
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4605)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/UserViews?userId={user_id}&presetViews=tvshows"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let views: Value = serde_json::from_slice(&body)?;
        let series_id = jellyfin_guid_string(series.id);
        assert_eq!(views["TotalRecordCount"], 1);
        assert_eq!(views["Items"][0]["Name"].as_str(), Some("Series"));
        assert_eq!(views["Items"][0]["Id"].as_str(), Some(series_id.as_str()));
        assert_eq!(
            views["Items"][0]["CollectionType"].as_str(),
            Some("tvshows")
        );

        let repeated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!(
                        "/UserViews?userId={user_id}&presetViews=movies&presetViews=tvshows"
                    ))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(repeated_response.status(), StatusCode::OK);
        let repeated_body = to_bytes(repeated_response.into_body(), 64 * 1024).await?;
        let repeated_views: Value = serde_json::from_slice(&repeated_body)?;
        let movies_id = jellyfin_guid_string(movies.id);
        assert_eq!(repeated_views["TotalRecordCount"], 2);
        assert_eq!(
            repeated_views["Items"][0]["Id"].as_str(),
            Some(movies_id.as_str())
        );
        assert_eq!(
            repeated_views["Items"][1]["Id"].as_str(),
            Some(series_id.as_str())
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn grouping_options_should_sort_by_name() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "grouping-options-sort")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let zulu_path = root.join("zulu");
        let alpha_path = root.join("alpha");
        std::fs::create_dir_all(&zulu_path)?;
        std::fs::create_dir_all(&alpha_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Zulu".to_string(),
                path: zulu_path.display().to_string(),
                collection_type: None,
            },
        )?;
        let alpha = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Alpha".to_string(),
                path: alpha_path.display().to_string(),
                collection_type: None,
            },
        )?;

        let user_id = actor.user_id().context("authenticated user")?;
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4610)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/UserViews/GroupingOptions?userId={user_id}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let grouping: Value = serde_json::from_slice(&body)?;
        let alpha_id = jellyfin_guid_string(alpha.id);
        assert_eq!(grouping.as_array().map(Vec::len), Some(2));
        assert_eq!(grouping[0]["Name"].as_str(), Some("Alpha"));
        assert_eq!(grouping[0]["Id"].as_str(), Some(alpha_id.as_str()));
        assert_eq!(grouping[1]["Name"].as_str(), Some("Zulu"));

        Ok(())
    })
    .await
}

#[tokio::test]
async fn media_folders_should_sort_by_name() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "media-folders-sort")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let zulu_path = root.join("media-zulu");
        let alpha_path = root.join("media-alpha");
        std::fs::create_dir_all(&zulu_path)?;
        std::fs::create_dir_all(&alpha_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Zulu".to_string(),
                path: zulu_path.display().to_string(),
                collection_type: None,
            },
        )?;
        let alpha = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Alpha".to_string(),
                path: alpha_path.display().to_string(),
                collection_type: None,
            },
        )?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4611)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/MediaFolders")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        let media_folders: Value = serde_json::from_slice(&body)?;
        let alpha_id = jellyfin_guid_string(alpha.id);
        assert_eq!(media_folders["TotalRecordCount"], 2);
        assert_eq!(media_folders["Items"][0]["Name"].as_str(), Some("Alpha"));
        assert_eq!(
            media_folders["Items"][0]["Id"].as_str(),
            Some(alpha_id.as_str())
        );
        assert_eq!(media_folders["Items"][1]["Name"].as_str(), Some("Zulu"));

        Ok(())
    })
    .await
}

#[tokio::test]
async fn library_refresh_should_return_no_content_when_scan_fails() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "library-refresh-failure")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let missing_path = root.join("missing-refresh-root");
        std::fs::create_dir_all(&missing_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Missing".to_string(),
                path: missing_path.display().to_string(),
                collection_type: None,
            },
        )?;
        std::fs::remove_dir_all(&missing_path)?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4611)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/Refresh")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        Ok(())
    })
    .await
}

async fn library_compat_routes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let temp = tempdir()?;
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "library-compat")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let library_path = temp.path().join("movies");
    std::fs::create_dir_all(&library_path)?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    let root_id = jellyfin_guid_string(root.id);
    let stored_library_path = root.path.clone();
    let user_id = actor.user_id().expect("authenticated user").to_string();
    let server_id = app.installation_id()?;
    let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(std::net::SocketAddr::from(
        ([127, 0, 0, 1], 4600),
    )));

    let unauth_media = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/MediaFolders")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_media.status(), StatusCode::UNAUTHORIZED);

    let unauth_available_options = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Libraries/AvailableOptions?libraryContentType=tvshows")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_available_options.status(), StatusCode::UNAUTHORIZED);

    let invalid_available_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Libraries/AvailableOptions?libraryContentType=aliens")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        invalid_available_options_response.status(),
        StatusCode::BAD_REQUEST
    );

    let missing_media_update_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Media/Updated")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_media_update_body_response.status(),
        StatusCode::BAD_REQUEST
    );

    let media_update_body = serde_json::to_vec(&serde_json::json!({
        "Updates": [
            {
                "Path": &stored_library_path
            }
        ]
    }))?;
    let media_update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Media/Updated")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(media_update_body.clone()))?,
        )
        .await?;
    assert_eq!(media_update_response.status(), StatusCode::NO_CONTENT);

    let viewer_token = viewer_access_token(&app, "library-compat-viewer")?;
    let viewer_media_update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Media/Updated")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(media_update_body))?,
        )
        .await?;
    assert_eq!(
        viewer_media_update_response.status(),
        StatusCode::NO_CONTENT
    );

    let unauth_series_added_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Series/Added?tvdbId=series-1")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauth_series_added_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let series_added_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Series/Added?tvdbId=series-1")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_added_response.status(), StatusCode::NO_CONTENT);

    let series_updated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Series/Updated?TvdbId=series-1")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(series_updated_response.status(), StatusCode::NO_CONTENT);

    let movies_added_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Movies/Added?imdbId=tt0000001")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(movies_added_response.status(), StatusCode::NO_CONTENT);

    let movies_updated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/Movies/Updated?TmdbId=movie-1")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(movies_updated_response.status(), StatusCode::NO_CONTENT);

    let available_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Libraries/AvailableOptions?libraryContentType=tvshows&isNewLibrary=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(available_options_response.status(), StatusCode::OK);
    let available_options_body =
        to_bytes(available_options_response.into_body(), 64 * 1024).await?;
    let available_options: Value = serde_json::from_slice(&available_options_body)?;
    let pascal_available_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Libraries/AvailableOptions?LibraryContentType=tvshows&IsNewLibrary=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(pascal_available_options_response.status(), StatusCode::OK);
    let pascal_available_options_body =
        to_bytes(pascal_available_options_response.into_body(), 64 * 1024).await?;
    let pascal_available_options: Value = serde_json::from_slice(&pascal_available_options_body)?;
    assert_eq!(
        pascal_available_options["TypeOptions"]
            .as_array()
            .map(Vec::len),
        available_options["TypeOptions"].as_array().map(Vec::len)
    );
    assert_eq!(
        pascal_available_options["TypeOptions"][0]["Type"].as_str(),
        available_options["TypeOptions"][0]["Type"].as_str()
    );
    assert_eq!(
        available_options["MetadataSavers"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        available_options["MetadataReaders"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        available_options["SubtitleFetchers"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        available_options["LyricFetchers"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        available_options["MediaSegmentProviders"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        available_options["TypeOptions"].as_array().map(Vec::len),
        Some(3)
    );
    assert_eq!(
        available_options["TypeOptions"][0]["Type"].as_str(),
        Some("Series")
    );
    assert_eq!(
        available_options["TypeOptions"][1]["Type"].as_str(),
        Some("Season")
    );
    assert_eq!(
        available_options["TypeOptions"][2]["Type"].as_str(),
        Some("Episode")
    );
    assert_eq!(
        available_options["TypeOptions"][0]["SupportedImageTypes"],
        serde_json::json!(["Primary", "Backdrop", "Logo", "Thumb"])
    );
    assert_eq!(
        available_options["TypeOptions"][1]["SupportedImageTypes"],
        serde_json::json!(["Primary"])
    );
    assert_eq!(
        available_options["TypeOptions"][2]["SupportedImageTypes"],
        serde_json::json!(["Primary"])
    );
    assert_eq!(
        available_options["TypeOptions"][0]["DefaultImageOptions"]
            .as_array()
            .map(Vec::len),
        Some(6)
    );
    assert_eq!(
        available_options["TypeOptions"][0]["DefaultImageOptions"][0]["Type"].as_str(),
        Some("Backdrop")
    );
    assert_eq!(
        available_options["TypeOptions"][0]["DefaultImageOptions"][0]["Limit"],
        1
    );
    assert_eq!(
        available_options["TypeOptions"][0]["DefaultImageOptions"][0]["MinWidth"],
        1280
    );
    assert_eq!(
        available_options["TypeOptions"][1]["DefaultImageOptions"][0]["Limit"],
        0
    );
    assert_eq!(
        available_options["TypeOptions"][2]["DefaultImageOptions"][1]["Type"].as_str(),
        Some("Primary")
    );

    let virtual_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_response.status(), StatusCode::OK);
    let virtual_body = to_bytes(virtual_response.into_body(), 64 * 1024).await?;
    let virtual_folders: Value = serde_json::from_slice(&virtual_body)?;
    assert_eq!(virtual_folders.as_array().map(Vec::len), Some(1));
    assert_eq!(virtual_folders[0]["Name"].as_str(), Some("Movies"));
    assert_eq!(
        virtual_folders[0]["ItemId"].as_str(),
        Some(root_id.as_str())
    );
    assert_eq!(
        virtual_folders[0]["Locations"][0].as_str(),
        Some(stored_library_path.as_str())
    );
    let initial_library_options = &virtual_folders[0]["LibraryOptions"];
    assert_eq!(initial_library_options["Enabled"], true);
    assert_eq!(initial_library_options["EnablePhotos"], true);
    assert_eq!(initial_library_options["EnableRealtimeMonitor"], false);
    assert_eq!(initial_library_options["EnableLUFSScan"], false);
    assert_eq!(
        initial_library_options["EnableAutomaticSeriesGrouping"],
        true
    );
    assert_eq!(
        initial_library_options["SeasonZeroDisplayName"].as_str(),
        Some("Specials")
    );
    assert_eq!(
        initial_library_options["SkipSubtitlesIfAudioTrackMatches"],
        true
    );
    assert_eq!(initial_library_options["RequirePerfectSubtitleMatch"], true);
    assert_eq!(initial_library_options["SaveSubtitlesWithMedia"], true);
    assert_eq!(
        initial_library_options["AllowEmbeddedSubtitles"].as_str(),
        Some("AllowAll")
    );
    assert_eq!(
        initial_library_options["DisabledSubtitleFetchers"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        initial_library_options["TypeOptions"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        initial_library_options["CustomTagDelimiters"]
            .as_array()
            .map(Vec::len),
        Some(4)
    );
    for nullable_default in [
        "PreferredMetadataLanguage",
        "MetadataCountryCode",
        "MetadataSavers",
        "LocalMetadataReaderOrder",
        "SubtitleDownloadLanguages",
    ] {
        assert!(
            matches!(
                initial_library_options.get(nullable_default),
                Some(Value::Null)
            ),
            "missing nullable Jellyfin library option field {nullable_default}"
        );
    }
    assert_eq!(
        initial_library_options["PathInfos"][0]["Path"].as_str(),
        Some(stored_library_path.as_str())
    );

    let media_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/MediaFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(media_response.status(), StatusCode::OK);
    let media_body = to_bytes(media_response.into_body(), 64 * 1024).await?;
    let media_folders: Value = serde_json::from_slice(&media_body)?;
    assert_eq!(media_folders["TotalRecordCount"], 1);
    assert_eq!(media_folders["StartIndex"], 0);
    assert_eq!(media_folders["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(media_folders["Items"][0]["Name"].as_str(), Some("Movies"));
    assert_eq!(
        media_folders["Items"][0]["ServerId"].as_str(),
        Some(server_id.as_str())
    );
    assert_eq!(
        media_folders["Items"][0]["Type"].as_str(),
        Some("CollectionFolder")
    );
    assert_eq!(
        media_folders["Items"][0]["MediaType"].as_str(),
        Some("Unknown")
    );
    assert_eq!(media_folders["Items"][0]["IsFolder"], true);
    assert!(media_folders["Items"][0]["OriginalTitle"].is_null());
    assert!(media_folders["Items"][0]["PremiereDate"].is_null());
    assert!(media_folders["Items"][0]["DisplayPreferencesId"].is_null());
    assert_eq!(
        media_folders["Items"][0]["ExternalUrls"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        media_folders["Items"][0]["ImageBlurHashes"]
            .as_object()
            .map(serde_json::Map::len),
        Some(0)
    );

    let hidden_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/MediaFolders?isHidden=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(hidden_response.status(), StatusCode::OK);
    let hidden_body = to_bytes(hidden_response.into_body(), 64 * 1024).await?;
    let hidden: Value = serde_json::from_slice(&hidden_body)?;
    assert_eq!(hidden["TotalRecordCount"], 0);
    assert_eq!(hidden["Items"].as_array().map(Vec::len), Some(0));

    let pascal_hidden_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/MediaFolders?IsHidden=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(pascal_hidden_response.status(), StatusCode::OK);
    let pascal_hidden_body = to_bytes(pascal_hidden_response.into_body(), 64 * 1024).await?;
    let pascal_hidden: Value = serde_json::from_slice(&pascal_hidden_body)?;
    assert_eq!(pascal_hidden["TotalRecordCount"], 0);
    assert_eq!(pascal_hidden["Items"].as_array().map(Vec::len), Some(0));

    let physical_paths_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/PhysicalPaths")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(physical_paths_response.status(), StatusCode::OK);
    let physical_paths_body = to_bytes(physical_paths_response.into_body(), 64 * 1024).await?;
    let physical_paths: Value = serde_json::from_slice(&physical_paths_body)?;
    assert_eq!(physical_paths.as_array().map(Vec::len), Some(1));
    assert_eq!(
        physical_paths[0].as_str(),
        Some(stored_library_path.as_str())
    );

    let views_unauth_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/UserViews")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(views_unauth_response.status(), StatusCode::UNAUTHORIZED);

    let views_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/UserViews?userId={user_id}&includeExternalContent=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(views_response.status(), StatusCode::OK);
    let views_body = to_bytes(views_response.into_body(), 64 * 1024).await?;
    let views: Value = serde_json::from_slice(&views_body)?;
    assert_eq!(views["TotalRecordCount"], 1);
    assert_eq!(views["StartIndex"], 0);
    assert_eq!(views["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(views["Items"][0]["Name"].as_str(), Some("Movies"));
    assert_eq!(views["Items"][0]["Id"].as_str(), Some(root_id.as_str()));
    assert_eq!(views["Items"][0]["Type"].as_str(), Some("CollectionFolder"));
    assert_eq!(views["Items"][0]["MediaType"].as_str(), Some("Unknown"));
    assert_eq!(views["Items"][0]["IsFolder"], true);
    assert_eq!(
        views["Items"][0]["Path"].as_str(),
        Some(stored_library_path.as_str())
    );
    assert_eq!(
        views["Items"][0]["DisplayPreferencesId"].as_str(),
        Some(root_id.as_str())
    );
    assert_eq!(views["Items"][0]["UserData"]["Played"], false);
    assert!(views["Items"][0]["OriginalTitle"].is_null());
    assert!(views["Items"][0]["PremiereDate"].is_null());
    assert_eq!(
        views["Items"][0]["ExternalUrls"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        views["Items"][0]["ImageBlurHashes"]
            .as_object()
            .map(serde_json::Map::len),
        Some(0)
    );

    let pascal_views_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/UserViews?UserId={user_id}&IncludeExternalContent=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(pascal_views_response.status(), StatusCode::OK);
    let pascal_views_body = to_bytes(pascal_views_response.into_body(), 64 * 1024).await?;
    let pascal_views: Value = serde_json::from_slice(&pascal_views_body)?;
    assert_eq!(pascal_views["TotalRecordCount"], 1);
    assert_eq!(
        pascal_views["Items"][0]["Id"].as_str(),
        Some(root_id.as_str())
    );

    let hidden_views_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserViews?userId={user_id}&includeHidden=true"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(hidden_views_response.status(), StatusCode::OK);
    let hidden_views_body = to_bytes(hidden_views_response.into_body(), 64 * 1024).await?;
    let hidden_views: Value = serde_json::from_slice(&hidden_views_body)?;
    assert_eq!(hidden_views["TotalRecordCount"], 1);
    assert_eq!(
        hidden_views["Items"][0]["Id"].as_str(),
        Some(root_id.as_str())
    );

    let pascal_hidden_views_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserViews?UserId={user_id}&IncludeHidden=true"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(pascal_hidden_views_response.status(), StatusCode::OK);
    let pascal_hidden_views_body =
        to_bytes(pascal_hidden_views_response.into_body(), 64 * 1024).await?;
    let pascal_hidden_views: Value = serde_json::from_slice(&pascal_hidden_views_body)?;
    assert_eq!(pascal_hidden_views["TotalRecordCount"], 1);
    assert_eq!(
        pascal_hidden_views["Items"][0]["Id"].as_str(),
        Some(root_id.as_str())
    );

    let legacy_views_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Views"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_views_response.status(), StatusCode::OK);
    let legacy_views_body = to_bytes(legacy_views_response.into_body(), 64 * 1024).await?;
    let legacy_views: Value = serde_json::from_slice(&legacy_views_body)?;
    assert_eq!(
        legacy_views["Items"][0]["Id"].as_str(),
        Some(root_id.as_str())
    );

    let grouping_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserViews/GroupingOptions?userId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(grouping_response.status(), StatusCode::OK);
    let grouping_body = to_bytes(grouping_response.into_body(), 64 * 1024).await?;
    let grouping: Value = serde_json::from_slice(&grouping_body)?;
    assert_eq!(grouping.as_array().map(Vec::len), Some(1));
    assert_eq!(grouping[0]["Name"].as_str(), Some("Movies"));
    assert_eq!(grouping[0]["Id"].as_str(), Some(root_id.as_str()));

    let legacy_grouping_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/GroupingOptions"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_grouping_response.status(), StatusCode::OK);

    let shows_path = temp.path().join("shows");
    std::fs::create_dir_all(&shows_path)?;
    let renamed_series_media_path = shows_path.join("S01E01 - Rename Refresh.mkv");
    std::fs::write(&renamed_series_media_path, b"rename refresh video bytes")?;
    let canonical_renamed_series_media_path = renamed_series_media_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let canonical_shows_path = shows_path.canonicalize()?.to_string_lossy().into_owned();
    let add_virtual_folder_body = serde_json::to_vec(&serde_json::json!({
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": shows_path.display().to_string()
                }
            ]
        }
    }))?;
    let padded_name_query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("name", " Shows")
        .append_pair("collectionType", "tvshows")
        .finish();
    let padded_name_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Library/VirtualFolders?{padded_name_query}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_virtual_folder_body.clone()))?,
        )
        .await?;
    assert_eq!(padded_name_response.status(), StatusCode::BAD_REQUEST);
    let invalid_collection_type_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders?name=InvalidType&collectionType=photos")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_virtual_folder_body.clone()))?,
        )
        .await?;
    assert_eq!(
        invalid_collection_type_response.status(),
        StatusCode::BAD_REQUEST
    );
    let add_virtual_folder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders?name=Shows&collectionType=tvshows")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_virtual_folder_body))?,
        )
        .await?;
    assert_eq!(add_virtual_folder_response.status(), StatusCode::NO_CONTENT);

    let duplicate_shows_path = temp.path().join("shows-duplicate");
    std::fs::create_dir_all(&duplicate_shows_path)?;
    let canonical_duplicate_shows_path = duplicate_shows_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let duplicate_virtual_folder_body = serde_json::to_vec(&serde_json::json!({
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": duplicate_shows_path.display().to_string()
                }
            ]
        }
    }))?;
    let duplicate_virtual_folder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders?name=Shows&collectionType=tvshows")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(duplicate_virtual_folder_body))?,
        )
        .await?;
    assert_eq!(
        duplicate_virtual_folder_response.status(),
        StatusCode::NO_CONTENT
    );

    let virtual_after_duplicate_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_duplicate_response.status(), StatusCode::OK);
    let virtual_after_duplicate_body =
        to_bytes(virtual_after_duplicate_response.into_body(), 64 * 1024).await?;
    let virtual_after_duplicate: Value = serde_json::from_slice(&virtual_after_duplicate_body)?;
    let duplicate_shows_folder = virtual_after_duplicate
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Shows2"))
        })
        .context("missing Jellyfin-suffixed duplicate virtual folder")?;
    assert_eq!(
        duplicate_shows_folder["Locations"][0].as_str(),
        Some(canonical_duplicate_shows_path.as_str())
    );

    let remove_duplicate_virtual_folder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/Library/VirtualFolders?name=Shows2")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        remove_duplicate_virtual_folder_response.status(),
        StatusCode::NO_CONTENT
    );

    let virtual_after_add_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_add_response.status(), StatusCode::OK);
    let virtual_after_add_body =
        to_bytes(virtual_after_add_response.into_body(), 64 * 1024).await?;
    let virtual_after_add: Value = serde_json::from_slice(&virtual_after_add_body)?;
    assert_eq!(virtual_after_add.as_array().map(Vec::len), Some(2));
    let shows_folder = virtual_after_add
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Shows"))
        })
        .expect("added Shows virtual folder");
    assert_eq!(
        shows_folder["Locations"][0].as_str(),
        Some(canonical_shows_path.as_str())
    );
    assert_eq!(shows_folder["CollectionType"].as_str(), Some("tvshows"));
    assert_eq!(shows_folder["LibraryOptions"]["Enabled"], true);

    let rename_virtual_folder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/Name?name=Shows&newName=Series&refreshLibrary=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        rename_virtual_folder_response.status(),
        StatusCode::NO_CONTENT
    );

    let virtual_after_rename_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_rename_response.status(), StatusCode::OK);
    let virtual_after_rename_body =
        to_bytes(virtual_after_rename_response.into_body(), 64 * 1024).await?;
    let virtual_after_rename: Value = serde_json::from_slice(&virtual_after_rename_body)?;
    assert_eq!(virtual_after_rename.as_array().map(Vec::len), Some(2));
    let series_folder = virtual_after_rename
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing renamed virtual folder")?;
    assert_eq!(
        series_folder["Locations"][0].as_str(),
        Some(canonical_shows_path.as_str())
    );
    assert_eq!(series_folder["CollectionType"].as_str(), Some("tvshows"));
    let renamed_series_item_id = series_folder["ItemId"]
        .as_str()
        .context("renamed series item id")?;
    let renamed_series_root_id = renamed_series_item_id.parse::<LibraryId>()?;
    let renamed_series_candidates =
        app.library_ingest_candidates(&actor, Some(renamed_series_root_id))?;
    assert!(
        renamed_series_candidates.iter().any(|candidate| {
            candidate.media_source.path == canonical_renamed_series_media_path
        })
    );
    assert_eq!(
        virtual_after_rename.as_array().and_then(|folders| folders
            .iter()
            .find(|folder| folder["Name"].as_str() == Some("Shows"))),
        None
    );

    let rename_conflict_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/Name?name=Series&newName=Movies")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(rename_conflict_response.status(), StatusCode::CONFLICT);

    let updated_series_path = temp.path().join("series-updated");
    std::fs::create_dir_all(&updated_series_path)?;
    let canonical_updated_series_path = updated_series_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let update_media_path_body = serde_json::to_vec(&serde_json::json!({
        "Name": "Series",
        "PathInfo": {
            "Path": updated_series_path.display().to_string()
        }
    }))?;
    let update_media_path_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/Paths/Update")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(update_media_path_body))?,
        )
        .await?;
    assert_eq!(update_media_path_response.status(), StatusCode::NO_CONTENT);

    let virtual_after_path_update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_path_update_response.status(), StatusCode::OK);
    let virtual_after_path_update_body =
        to_bytes(virtual_after_path_update_response.into_body(), 64 * 1024).await?;
    let virtual_after_path_update: Value = serde_json::from_slice(&virtual_after_path_update_body)?;
    let updated_series_folder = virtual_after_path_update
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing path-updated virtual folder")?;
    assert_eq!(
        updated_series_folder["Locations"][0].as_str(),
        Some(canonical_updated_series_path.as_str())
    );
    assert_eq!(
        updated_series_folder["LibraryOptions"]["PathInfos"][0]["Path"].as_str(),
        Some(canonical_updated_series_path.as_str())
    );
    let series_item_id = updated_series_folder["ItemId"]
        .as_str()
        .context("missing path-updated item id")?
        .to_string();

    let options_series_path = temp.path().join("series-options");
    std::fs::create_dir_all(&options_series_path)?;
    let canonical_options_series_path = options_series_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let update_library_options_body = serde_json::to_vec(&serde_json::json!({
        "Id": series_item_id,
        "LibraryOptions": {
            "Enabled": true,
            "PathInfos": [
                {
                    "Path": options_series_path.display().to_string()
                }
            ]
        }
    }))?;
    let update_library_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/LibraryOptions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(update_library_options_body))?,
        )
        .await?;
    assert_eq!(
        update_library_options_response.status(),
        StatusCode::NO_CONTENT
    );

    let virtual_after_options_update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        virtual_after_options_update_response.status(),
        StatusCode::OK
    );
    let virtual_after_options_update_body =
        to_bytes(virtual_after_options_update_response.into_body(), 64 * 1024).await?;
    let virtual_after_options_update: Value =
        serde_json::from_slice(&virtual_after_options_update_body)?;
    let options_updated_series_folder = virtual_after_options_update
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing library-options-updated virtual folder")?;
    assert_eq!(
        options_updated_series_folder["Locations"][0].as_str(),
        Some(canonical_options_series_path.as_str())
    );
    assert_eq!(
        options_updated_series_folder["LibraryOptions"]["PathInfos"][0]["Path"].as_str(),
        Some(canonical_options_series_path.as_str())
    );

    let options_extra_series_path = temp.path().join("series-options-extra");
    std::fs::create_dir_all(&options_extra_series_path)?;
    let canonical_options_extra_series_path = options_extra_series_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let update_multi_path_library_options_body = serde_json::to_vec(&serde_json::json!({
        "Id": options_updated_series_folder["ItemId"].as_str(),
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": options_series_path.display().to_string()
                },
                {
                    "Path": options_extra_series_path.display().to_string()
                }
            ]
        }
    }))?;
    let update_multi_path_library_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/LibraryOptions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(update_multi_path_library_options_body))?,
        )
        .await?;
    assert_eq!(
        update_multi_path_library_options_response.status(),
        StatusCode::NO_CONTENT
    );
    let virtual_after_multi_path_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        virtual_after_multi_path_options_response.status(),
        StatusCode::OK
    );
    let virtual_after_multi_path_options_body = to_bytes(
        virtual_after_multi_path_options_response.into_body(),
        64 * 1024,
    )
    .await?;
    let virtual_after_multi_path_options: Value =
        serde_json::from_slice(&virtual_after_multi_path_options_body)?;
    let multi_path_options_series_folder = virtual_after_multi_path_options
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing multi-path library-options virtual folder")?;
    let multi_path_options_locations = multi_path_options_series_folder["Locations"]
        .as_array()
        .context("multi-path options locations")?;
    assert!(
        multi_path_options_locations
            .iter()
            .any(|path| { path.as_str() == Some(canonical_options_series_path.as_str()) })
    );
    assert!(
        multi_path_options_locations
            .iter()
            .any(|path| { path.as_str() == Some(canonical_options_extra_series_path.as_str()) })
    );
    let multi_path_options_path_infos =
        multi_path_options_series_folder["LibraryOptions"]["PathInfos"]
            .as_array()
            .context("multi-path options path infos")?;
    assert!(multi_path_options_path_infos.iter().any(|path_info| {
        path_info["Path"].as_str() == Some(canonical_options_extra_series_path.as_str())
    }));

    let replace_single_path_library_options_body = serde_json::to_vec(&serde_json::json!({
        "Id": options_updated_series_folder["ItemId"].as_str(),
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": options_series_path.display().to_string()
                }
            ]
        }
    }))?;
    let replace_single_path_library_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/LibraryOptions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(replace_single_path_library_options_body))?,
        )
        .await?;
    assert_eq!(
        replace_single_path_library_options_response.status(),
        StatusCode::NO_CONTENT
    );
    let virtual_after_single_path_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        virtual_after_single_path_options_response.status(),
        StatusCode::OK
    );
    let virtual_after_single_path_options_body = to_bytes(
        virtual_after_single_path_options_response.into_body(),
        64 * 1024,
    )
    .await?;
    let virtual_after_single_path_options: Value =
        serde_json::from_slice(&virtual_after_single_path_options_body)?;
    let single_path_options_series_folder = virtual_after_single_path_options
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing single-path library-options virtual folder")?;
    let single_path_options_locations = single_path_options_series_folder["Locations"]
        .as_array()
        .context("single-path options locations")?;
    assert_eq!(single_path_options_locations.len(), 1);
    assert_eq!(
        single_path_options_locations[0].as_str(),
        Some(canonical_options_series_path.as_str())
    );
    assert!(
        single_path_options_locations
            .iter()
            .all(|path| { path.as_str() != Some(canonical_options_extra_series_path.as_str()) })
    );

    let missing_library_options_body = serde_json::to_vec(&serde_json::json!({
        "Id": "00000000-0000-0000-0000-000000000000",
        "LibraryOptions": {
            "PathInfos": []
        }
    }))?;
    let missing_library_options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/LibraryOptions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(missing_library_options_body))?,
        )
        .await?;
    assert_eq!(
        missing_library_options_response.status(),
        StatusCode::NOT_FOUND
    );

    let add_existing_media_path_body = serde_json::to_vec(&serde_json::json!({
        "Name": "Series",
        "PathInfo": {
            "Path": options_series_path.display().to_string()
        }
    }))?;
    let add_existing_media_path_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/Paths")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_existing_media_path_body))?,
        )
        .await?;
    assert_eq!(
        add_existing_media_path_response.status(),
        StatusCode::NO_CONTENT
    );

    let extra_series_path = temp.path().join("series-extra");
    std::fs::create_dir_all(&extra_series_path)?;
    let extra_media_path = extra_series_path.join("S01E01 - Extra Path.mkv");
    std::fs::write(&extra_media_path, b"extra path video bytes")?;
    let canonical_extra_media_path = extra_media_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let add_extra_media_path_body = serde_json::to_vec(&serde_json::json!({
        "Name": "Series",
        "Path": extra_series_path.display().to_string()
    }))?;
    let add_extra_media_path_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders/Paths?refreshLibrary=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_extra_media_path_body))?,
        )
        .await?;
    assert_eq!(
        add_extra_media_path_response.status(),
        StatusCode::NO_CONTENT
    );
    let canonical_extra_series_path = extra_series_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let virtual_after_extra_path_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_extra_path_response.status(), StatusCode::OK);
    let virtual_after_extra_path_body =
        to_bytes(virtual_after_extra_path_response.into_body(), 64 * 1024).await?;
    let virtual_after_extra_path: Value = serde_json::from_slice(&virtual_after_extra_path_body)?;
    let extra_path_series_folder = virtual_after_extra_path
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Series"))
        })
        .context("missing add-extra-path virtual folder")?;
    let extra_path_locations = extra_path_series_folder["Locations"]
        .as_array()
        .context("extra path locations")?;
    assert!(
        extra_path_locations
            .iter()
            .any(|path| { path.as_str() == Some(canonical_extra_series_path.as_str()) })
    );
    let physical_paths_after_extra_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/PhysicalPaths")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(physical_paths_after_extra_response.status(), StatusCode::OK);
    let physical_paths_after_extra_body =
        to_bytes(physical_paths_after_extra_response.into_body(), 64 * 1024).await?;
    let physical_paths_after_extra: Value =
        serde_json::from_slice(&physical_paths_after_extra_body)?;
    assert!(physical_paths_after_extra.as_array().is_some_and(|paths| {
        paths
            .iter()
            .any(|path| path.as_str() == Some(canonical_extra_series_path.as_str()))
    }));
    let series_root_id = series_item_id.parse::<LibraryId>()?;
    let extra_path_candidates = app.library_ingest_candidates(&actor, Some(series_root_id))?;
    assert!(
        extra_path_candidates
            .iter()
            .any(|candidate| { candidate.media_source.path == canonical_extra_media_path })
    );

    let archive_path = temp.path().join("archive");
    std::fs::create_dir_all(&archive_path)?;
    let canonical_archive_path = archive_path.canonicalize()?.to_string_lossy().into_owned();
    let add_archive_body = serde_json::to_vec(&serde_json::json!({
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": archive_path.display().to_string()
                }
            ]
        }
    }))?;
    let add_archive_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Library/VirtualFolders?name=Archive&collectionType=mixed")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(add_archive_body))?,
        )
        .await?;
    assert_eq!(add_archive_response.status(), StatusCode::NO_CONTENT);

    let movies_refresh_media_path = library_path.join("Refresh Via Remove Path.mkv");
    std::fs::write(
        &movies_refresh_media_path,
        b"remaining library refresh video bytes",
    )?;
    let canonical_movies_refresh_media_path = movies_refresh_media_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let remove_media_path_query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("name", "Archive")
        .append_pair("path", &canonical_archive_path)
        .append_pair("refreshLibrary", "true")
        .finish();
    let remove_media_path_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Library/VirtualFolders/Paths?{remove_media_path_query}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remove_media_path_response.status(), StatusCode::NO_CONTENT);
    let movies_root_id = root_id.parse::<LibraryId>()?;
    let movies_refresh_candidates = app.library_ingest_candidates(&actor, Some(movies_root_id))?;
    assert!(
        movies_refresh_candidates.iter().any(|candidate| {
            candidate.media_source.path == canonical_movies_refresh_media_path
        })
    );

    let virtual_after_path_remove_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_path_remove_response.status(), StatusCode::OK);
    let virtual_after_path_remove_body =
        to_bytes(virtual_after_path_remove_response.into_body(), 64 * 1024).await?;
    let virtual_after_path_remove: Value = serde_json::from_slice(&virtual_after_path_remove_body)?;
    assert_eq!(
        virtual_after_path_remove
            .as_array()
            .and_then(|folders| folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Archive"))),
        None
    );
    assert!(virtual_after_path_remove.as_array().is_some_and(|folders| {
        folders
            .iter()
            .any(|folder| folder["Name"].as_str() == Some("Series"))
    }));

    let remove_virtual_folder_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/Library/VirtualFolders?name=Series&refreshLibrary=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        remove_virtual_folder_response.status(),
        StatusCode::NO_CONTENT
    );

    let virtual_after_remove_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_remove_response.status(), StatusCode::OK);
    let virtual_after_remove_body =
        to_bytes(virtual_after_remove_response.into_body(), 64 * 1024).await?;
    let virtual_after_remove: Value = serde_json::from_slice(&virtual_after_remove_body)?;
    assert_eq!(virtual_after_remove.as_array().map(Vec::len), Some(1));
    assert_eq!(
        virtual_after_remove.as_array().and_then(|folders| folders
            .iter()
            .find(|folder| folder["Name"].as_str() == Some("Series"))),
        None
    );

    let query_body_path = temp.path().join("query-body-path");
    let query_path_one = temp.path().join("query-path-one");
    let query_path_two = temp.path().join("query-path-two");
    std::fs::create_dir_all(&query_body_path)?;
    std::fs::create_dir_all(&query_path_one)?;
    std::fs::create_dir_all(&query_path_two)?;
    let canonical_query_body_path = query_body_path
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let canonical_query_path_one = query_path_one
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let canonical_query_path_two = query_path_two
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let query_paths_value = format!("{},{}", query_path_two.display(), query_path_one.display());
    let query_paths_query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("name", "Query Paths")
        .append_pair("collectionType", "movies")
        .append_pair("paths", &query_paths_value)
        .finish();
    let query_paths_body = serde_json::to_vec(&serde_json::json!({
        "LibraryOptions": {
            "PathInfos": [
                {
                    "Path": query_body_path.display().to_string()
                }
            ]
        }
    }))?;
    let query_paths_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Library/VirtualFolders?{query_paths_query}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(query_paths_body))?,
        )
        .await?;
    assert_eq!(query_paths_response.status(), StatusCode::NO_CONTENT);

    let virtual_after_query_paths_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Library/VirtualFolders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(virtual_after_query_paths_response.status(), StatusCode::OK);
    let virtual_after_query_paths_body =
        to_bytes(virtual_after_query_paths_response.into_body(), 64 * 1024).await?;
    let virtual_after_query_paths: Value = serde_json::from_slice(&virtual_after_query_paths_body)?;
    let query_paths_folder = virtual_after_query_paths
        .as_array()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder["Name"].as_str() == Some("Query Paths"))
        })
        .context("missing query-paths virtual folder")?;
    let query_path_locations = query_paths_folder["Locations"]
        .as_array()
        .context("query paths locations")?;
    assert_eq!(query_path_locations.len(), 2);
    assert_eq!(
        query_path_locations[0].as_str(),
        Some(canonical_query_path_one.as_str())
    );
    assert_eq!(
        query_path_locations[1].as_str(),
        Some(canonical_query_path_two.as_str())
    );
    assert!(
        !query_path_locations
            .iter()
            .any(|path| path.as_str() == Some(canonical_query_body_path.as_str()))
    );

    Ok(())
}
