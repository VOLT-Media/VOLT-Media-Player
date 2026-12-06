use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::App;
use volt_server_core::library::commands::AddLibraryRoot;

mod support;

use support::{jellyfin_guid_string, owner_access_token, run_datastore_case};

#[tokio::test]
async fn first_time_setup_should_allow_library_structure_reads_without_token() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4618)),
        ));
        let virtual_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/VirtualFolders")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(virtual_response.status(), StatusCode::OK);
        let virtual_body = to_bytes(virtual_response.into_body(), 64 * 1024).await?;
        let virtual_folders: Value = serde_json::from_slice(&virtual_body)?;
        assert_eq!(virtual_folders.as_array().map(Vec::len), Some(0));

        let available_options_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Libraries/AvailableOptions?libraryContentType=tvshows&isNewLibrary=true")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(available_options_response.status(), StatusCode::OK);
        let available_options_body =
            to_bytes(available_options_response.into_body(), 64 * 1024).await?;
        let available_options: Value = serde_json::from_slice(&available_options_body)?;
        assert_eq!(
            available_options["TypeOptions"][0]["Type"].as_str(),
            Some("Series")
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn first_time_setup_should_allow_virtual_folder_mutations_without_token() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        assert!(app.owner_bootstrap_allowed()?);

        let library_path = root.join("first-setup-folder");
        std::fs::create_dir_all(&library_path)?;
        let canonical_library_path = library_path.canonicalize()?.to_string_lossy().into_owned();
        let add_query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", "First Setup")
            .append_pair("collectionType", "mixed")
            .append_pair("paths", &library_path.display().to_string())
            .finish();

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4619)),
        ));
        let add_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/Library/VirtualFolders?{add_query}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(add_response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/VirtualFolders")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(virtual_response.status(), StatusCode::OK);
        let virtual_body = to_bytes(virtual_response.into_body(), 64 * 1024).await?;
        let virtual_folders: Value = serde_json::from_slice(&virtual_body)?;
        assert_eq!(virtual_folders.as_array().map(Vec::len), Some(1));
        assert_eq!(virtual_folders[0]["Name"].as_str(), Some("First Setup"));
        assert_eq!(virtual_folders[0]["CollectionType"].as_str(), Some("mixed"));
        assert_eq!(
            virtual_folders[0]["Locations"][0].as_str(),
            Some(canonical_library_path.as_str())
        );

        let remove_query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", "First Setup")
            .finish();
        let remove_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/Library/VirtualFolders?{remove_query}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(remove_response.status(), StatusCode::NO_CONTENT);

        let empty_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/VirtualFolders")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(empty_response.status(), StatusCode::OK);
        let empty_body = to_bytes(empty_response.into_body(), 64 * 1024).await?;
        let empty_folders: Value = serde_json::from_slice(&empty_body)?;
        assert_eq!(empty_folders.as_array().map(Vec::len), Some(0));

        Ok(())
    })
    .await
}

#[tokio::test]
async fn enum_backed_library_queries_should_accept_numeric_values() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);

        let library_path = root.join("numeric-tvshows");
        std::fs::create_dir_all(&library_path)?;
        let add_query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", "Numeric Shows")
            .append_pair("collectionType", "1")
            .append_pair("paths", &library_path.display().to_string())
            .finish();

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4622)),
        ));
        let add_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/Library/VirtualFolders?{add_query}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(add_response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/VirtualFolders")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(virtual_response.status(), StatusCode::OK);
        let virtual_body = to_bytes(virtual_response.into_body(), 64 * 1024).await?;
        let virtual_folders: Value = serde_json::from_slice(&virtual_body)?;
        let numeric_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Numeric Shows"))
            })
            .context("missing numeric enum virtual folder")?;
        assert_eq!(numeric_folder["CollectionType"].as_str(), Some("tvshows"));

        let available_options_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Libraries/AvailableOptions?libraryContentType=2&isNewLibrary=true")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(available_options_response.status(), StatusCode::OK);
        let available_options_body =
            to_bytes(available_options_response.into_body(), 64 * 1024).await?;
        let available_options: Value = serde_json::from_slice(&available_options_body)?;
        let type_names = available_options["TypeOptions"]
            .as_array()
            .context("missing numeric enum type options")?
            .iter()
            .filter_map(|option| option["Type"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(type_names, vec!["Series", "Season", "Episode"]);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_virtual_folder_should_accept_library_options_without_paths() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-virtual-folder-options-only")?;
        let body = serde_json::to_vec(&serde_json::json!({
            "LibraryOptions": {
                "Enabled": false
            }
        }))?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4620)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders?name=Options%20Only&collectionType=mixed")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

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
        let folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Options Only"))
            })
            .context("missing options-only virtual folder")?;
        let managed_path = root.join("jellyfin-virtual-folders/options-only");
        let canonical_managed_path = managed_path.canonicalize()?.to_string_lossy().into_owned();
        assert_eq!(folder["CollectionType"].as_str(), Some("mixed"));
        assert_eq!(
            folder["Locations"][0].as_str(),
            Some(canonical_managed_path.as_str())
        );
        assert_eq!(
            folder["LibraryOptions"]["PathInfos"][0]["Path"].as_str(),
            Some(canonical_managed_path.as_str())
        );
        assert_eq!(folder["LibraryOptions"]["Enabled"].as_bool(), Some(false));
        let folder_item_id = folder["ItemId"]
            .as_str()
            .context("missing options-only virtual folder item id")?
            .to_string();

        let media_folders_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/MediaFolders")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(media_folders_response.status(), StatusCode::OK);
        let media_folders_body = to_bytes(media_folders_response.into_body(), 64 * 1024).await?;
        let media_folders: Value = serde_json::from_slice(&media_folders_body)?;
        assert_eq!(media_folders["Items"].as_array().map(Vec::len), Some(0));

        let update_body = serde_json::to_vec(&serde_json::json!({
            "Id": folder_item_id,
            "LibraryOptions": {
                "Enabled": true
            }
        }))?;
        let update_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/LibraryOptions")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(update_body))?,
            )
            .await?;
        assert_eq!(update_response.status(), StatusCode::NO_CONTENT);

        let updated_virtual_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/VirtualFolders")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(updated_virtual_response.status(), StatusCode::OK);
        let updated_virtual_body =
            to_bytes(updated_virtual_response.into_body(), 64 * 1024).await?;
        let updated_virtual_folders: Value = serde_json::from_slice(&updated_virtual_body)?;
        let updated_folder = updated_virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Options Only"))
            })
            .context("missing updated options-only virtual folder")?;
        assert_eq!(
            updated_folder["LibraryOptions"]["Enabled"].as_bool(),
            Some(true)
        );

        let updated_media_folders_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/MediaFolders")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(updated_media_folders_response.status(), StatusCode::OK);
        let updated_media_folders_body =
            to_bytes(updated_media_folders_response.into_body(), 64 * 1024).await?;
        let updated_media_folders: Value = serde_json::from_slice(&updated_media_folders_body)?;
        assert_eq!(
            updated_media_folders["Items"][0]["Name"].as_str(),
            Some("Options Only")
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_virtual_folder_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-virtual-folder-auth-before-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4626)),
        ));
        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders?name=Bad%20Body&collectionType=mixed")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let authenticated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders?name=Bad%20Body&collectionType=mixed")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(authenticated_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_library_options_should_disable_library_without_path_infos() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "disable-library-options")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("disable-options");
        std::fs::create_dir_all(&library_path)?;
        let library = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Disabled Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let body = serde_json::to_vec(&serde_json::json!({
            "Id": jellyfin_guid_string(library.id),
            "LibraryOptions": {
                "Enabled": false
            }
        }))?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4623)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/LibraryOptions")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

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
        let disabled_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Disabled Series"))
            })
            .context("missing disabled virtual folder")?;
        assert_eq!(
            disabled_folder["LibraryOptions"]["Enabled"].as_bool(),
            Some(false)
        );

        let media_folders_response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/Library/MediaFolders")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(media_folders_response.status(), StatusCode::OK);
        let media_folders_body = to_bytes(media_folders_response.into_body(), 64 * 1024).await?;
        let media_folders: Value = serde_json::from_slice(&media_folders_body)?;
        assert_eq!(media_folders["Items"].as_array().map(Vec::len), Some(0));

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_virtual_folder_should_accept_camel_case_body() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-virtual-folder-camel-body")?;

        let library_path = root.join("camel-folder");
        std::fs::create_dir_all(&library_path)?;
        let canonical_library_path = library_path.canonicalize()?.to_string_lossy().into_owned();
        let body = serde_json::to_vec(&serde_json::json!({
            "libraryOptions": {
                "pathInfos": [
                    {
                        "path": library_path.display().to_string()
                    }
                ]
            }
        }))?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4617)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders?name=Camel%20Folder&collectionType=mixed")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let camel_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Camel Folder"))
            })
            .context("missing camel-case virtual folder")?;
        assert_eq!(camel_folder["CollectionType"].as_str(), Some("mixed"));
        let library_options = camel_folder["LibraryOptions"]
            .as_object()
            .context("missing virtual folder library options")?;
        for nullable_default in [
            "PreferredMetadataLanguage",
            "MetadataCountryCode",
            "MetadataSavers",
            "LocalMetadataReaderOrder",
            "SubtitleDownloadLanguages",
        ] {
            assert!(
                matches!(library_options.get(nullable_default), Some(Value::Null)),
                "missing nullable Jellyfin library option field {nullable_default}"
            );
        }
        assert!(
            camel_folder["Locations"]
                .as_array()
                .is_some_and(|locations| locations
                    .iter()
                    .any(|path| path.as_str() == Some(canonical_library_path.as_str())))
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_media_path_should_return_bad_request_when_body_is_missing() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-media-path-missing-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4612)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_media_path_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-media-path-auth-before-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4627)),
        ));
        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let authenticated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(authenticated_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_media_path_should_return_not_found_when_path_does_not_exist() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-media-path-missing-path")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("add-media-path-existing-root");
        std::fs::create_dir_all(&library_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("movies".to_string()),
            },
        )?;
        let missing_path = root.join("missing-add-media-path");
        let body = serde_json::to_vec(&serde_json::json!({
            "Name": "Movies",
            "Path": missing_path.display().to_string()
        }))?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4624)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn add_media_path_should_accept_camel_case_body() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "add-media-path-camel-body")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("series");
        let extra_path = root.join("series-extra-camel");
        std::fs::create_dir_all(&library_path)?;
        std::fs::create_dir_all(&extra_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let canonical_extra_path = extra_path.canonicalize()?.to_string_lossy().into_owned();

        let body = serde_json::to_vec(&serde_json::json!({
            "name": "Series",
            "pathInfo": {
                "path": extra_path.display().to_string()
            }
        }))?;
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4614)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let series_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Series"))
            })
            .context("missing camel-case body virtual folder")?;
        assert!(
            series_folder["Locations"]
                .as_array()
                .is_some_and(|locations| locations
                    .iter()
                    .any(|path| path.as_str() == Some(canonical_extra_path.as_str())))
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn rename_virtual_folder_should_accept_camel_case_query() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "rename-virtual-folder-camel-query")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("rename-series");
        std::fs::create_dir_all(&library_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;

        let rename_query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", "Series")
            .append_pair("newName", "Serialized Shows")
            .append_pair("refreshLibrary", "false")
            .finish();
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4612)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/Library/VirtualFolders/Name?{rename_query}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let folders = virtual_folders
            .as_array()
            .context("virtual folders response was not an array")?;
        assert!(
            folders
                .iter()
                .any(|folder| folder["Name"].as_str() == Some("Serialized Shows"))
        );
        assert!(
            !folders
                .iter()
                .any(|folder| folder["Name"].as_str() == Some("Series"))
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_media_path_should_return_bad_request_when_body_is_missing() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "update-media-path-missing-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4613)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_media_path_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "update-media-path-auth-before-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4614)),
        ));
        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let authenticated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(authenticated_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_media_path_should_return_not_found_when_path_does_not_exist() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "update-media-path-missing-path")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("update-media-path-existing-root");
        std::fs::create_dir_all(&library_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let missing_path = root.join("missing-update-media-path");
        let body = serde_json::to_vec(&serde_json::json!({
            "Name": "Series",
            "PathInfo": {
                "Path": missing_path.display().to_string()
            }
        }))?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4625)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn remove_media_path_should_return_not_found_when_path_is_not_present() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "remove-media-path-missing-path")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("remove-media-path-existing-root");
        std::fs::create_dir_all(&library_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Archive".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("mixed".to_string()),
            },
        )?;
        let missing_path = root.join("missing-remove-media-path");
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", "Archive")
            .append_pair("path", &missing_path.display().to_string())
            .finish();

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4626)),
        ));
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/Library/VirtualFolders/Paths?{query}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_media_path_should_accept_camel_case_body() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "update-media-path-camel-body")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("series-update-original");
        let updated_path = root.join("series-update-camel");
        std::fs::create_dir_all(&library_path)?;
        std::fs::create_dir_all(&updated_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let canonical_updated_path = updated_path.canonicalize()?.to_string_lossy().into_owned();

        let body = serde_json::to_vec(&serde_json::json!({
            "name": "Series",
            "pathInfo": {
                "path": updated_path.display().to_string()
            }
        }))?;
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4615)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let series_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Series"))
            })
            .context("missing camel-case update virtual folder")?;
        assert_eq!(
            series_folder["Locations"][0].as_str(),
            Some(canonical_updated_path.as_str())
        );
        assert_eq!(
            series_folder["LibraryOptions"]["PathInfos"][0]["Path"].as_str(),
            Some(canonical_updated_path.as_str())
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn media_path_bodies_should_accept_pascal_case_path_info() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "media-path-pascal-body")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("series-pascal-original");
        let extra_path = root.join("series-pascal-extra");
        let updated_path = root.join("series-pascal-updated");
        std::fs::create_dir_all(&library_path)?;
        std::fs::create_dir_all(&extra_path)?;
        std::fs::create_dir_all(&updated_path)?;
        app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let canonical_updated_path = updated_path.canonicalize()?.to_string_lossy().into_owned();

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4617)),
        ));
        let add_body = serde_json::to_vec(&serde_json::json!({
            "Name": "Series",
            "PathInfo": {
                "Path": extra_path.display().to_string()
            }
        }))?;
        let add_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(add_body))?,
            )
            .await?;
        assert_eq!(add_response.status(), StatusCode::NO_CONTENT);

        let update_body = serde_json::to_vec(&serde_json::json!({
            "Name": "Series",
            "PathInfo": {
                "Path": updated_path.display().to_string()
            }
        }))?;
        let update_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/Paths/Update")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(update_body))?,
            )
            .await?;
        assert_eq!(update_response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let series_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Series"))
            })
            .context("missing PascalCase path-info virtual folder")?;
        let locations = series_folder["Locations"]
            .as_array()
            .context("missing PascalCase path-info locations")?;
        assert!(
            locations
                .iter()
                .any(|path| path.as_str() == Some(canonical_updated_path.as_str()))
        );
        let path_infos = series_folder["LibraryOptions"]["PathInfos"]
            .as_array()
            .context("missing PascalCase path-info options")?;
        assert!(
            path_infos.iter().any(
                |path_info| path_info["Path"].as_str() == Some(canonical_updated_path.as_str())
            )
        );

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_library_options_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "library-options-auth-before-body")?;

        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4618)),
        ));
        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/LibraryOptions")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let authenticated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/LibraryOptions")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(authenticated_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn update_library_options_should_accept_camel_case_body() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "library-options-camel-body")?;
        let actor = app.authenticate_access_token(&token, false)?;

        let library_path = root.join("series-options-original");
        let options_path = root.join("series-options-camel");
        std::fs::create_dir_all(&library_path)?;
        std::fs::create_dir_all(&options_path)?;
        let series = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Series".to_string(),
                path: library_path.display().to_string(),
                collection_type: Some("tvshows".to_string()),
            },
        )?;
        let series_item_id = jellyfin_guid_string(series.id);
        let canonical_options_path = options_path.canonicalize()?.to_string_lossy().into_owned();

        let body = serde_json::to_vec(&serde_json::json!({
            "id": series_item_id,
            "libraryOptions": {
                "pathInfos": [
                    {
                        "path": options_path.display().to_string()
                    }
                ]
            }
        }))?;
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4616)),
        ));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/VirtualFolders/LibraryOptions")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(body))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let virtual_response = router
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
        let series_folder = virtual_folders
            .as_array()
            .and_then(|folders| {
                folders
                    .iter()
                    .find(|folder| folder["Name"].as_str() == Some("Series"))
            })
            .context("missing camel-case library-options virtual folder")?;
        assert_eq!(
            series_folder["Locations"][0].as_str(),
            Some(canonical_options_path.as_str())
        );
        assert_eq!(
            series_folder["LibraryOptions"]["PathInfos"][0]["Path"].as_str(),
            Some(canonical_options_path.as_str())
        );

        Ok(())
    })
    .await
}
