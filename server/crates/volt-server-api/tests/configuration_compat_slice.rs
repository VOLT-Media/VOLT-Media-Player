use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::media_runtime::{HardwareAccelerationPolicyMode, HardwareAccelerationStackKind};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config.subtitle_artifacts_dir = root.join("artifacts").join("subtitles");
    config.metrics_export_enabled = true;
    config
}

fn access_token(app: &App, username: &str, client_device_id: &str) -> Result<String> {
    let auth = app.sign_in(SignInCommand {
        username: username.to_string(),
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

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    access_token(app, "owner", "configuration-compat-owner")
}

fn viewer_access_token(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", "configuration-compat-viewer")
}

#[tokio::test(flavor = "multi_thread")]
async fn system_configuration_should_require_authentication_after_setup() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        system_configuration_should_require_authentication_after_setup_case(config, expected_engine)
            .await
    })
    .await
}

async fn system_configuration_should_require_authentication_after_setup_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let viewer_token = viewer_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let authenticated = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(authenticated.status(), StatusCode::OK);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_writes_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let owner_token = owner_access_token(&app)?;
        let viewer_token = viewer_access_token(&app)?;
        let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            8096,
        ))));

        for uri in [
            "/System/Configuration",
            "/System/Configuration/encoding",
            "/System/Configuration/Branding",
        ] {
            let unauthenticated_response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(uri)
                        .header(CONTENT_TYPE, "application/json")
                        .body(Body::from("{not-json"))?,
                )
                .await?;
            assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

            let viewer_response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(uri)
                        .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                        .header(CONTENT_TYPE, "application/json")
                        .body(Body::from("{not-json"))?,
                )
                .await?;
            assert_eq!(viewer_response.status(), StatusCode::FORBIDDEN);

            let owner_response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(uri)
                        .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                        .header(CONTENT_TYPE, "application/json")
                        .body(Body::from("{not-json"))?,
                )
                .await?;
            assert_eq!(owner_response.status(), StatusCode::BAD_REQUEST);
        }

        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn system_configuration_should_return_jellyfin_style_config() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        system_configuration_should_return_jellyfin_style_config_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

async fn system_configuration_should_return_jellyfin_style_config_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let config: Value = serde_json::from_slice(&body)?;
    assert_eq!(config["IsStartupWizardCompleted"], true);
    assert_eq!(config["EnableMetrics"], true);
    assert_eq!(config["ServerName"], "VOLT");
    assert_eq!(
        config["PluginRepositories"].as_array().map(Vec::len),
        Some(0)
    );
    let metadata_options = config["MetadataOptions"]
        .as_array()
        .context("MetadataOptions should be an array")?;
    assert_eq!(metadata_options.len(), 9);
    let music_video = metadata_options
        .iter()
        .find(|option| option["ItemType"] == "MusicVideo")
        .context("MusicVideo metadata options should be present")?;
    assert_eq!(
        music_video["DisabledMetadataFetchers"],
        json!(["The Open Movie Database"])
    );
    assert_eq!(
        music_video["DisabledImageFetchers"],
        json!(["The Open Movie Database"])
    );
    let music_album = metadata_options
        .iter()
        .find(|option| option["ItemType"] == "MusicAlbum")
        .context("MusicAlbum metadata options should be present")?;
    assert_eq!(
        music_album["DisabledMetadataFetchers"],
        json!(["TheAudioDB"])
    );
    let music_artist = metadata_options
        .iter()
        .find(|option| option["ItemType"] == "MusicArtist")
        .context("MusicArtist metadata options should be present")?;
    assert_eq!(
        music_artist["DisabledMetadataFetchers"],
        json!(["TheAudioDB"])
    );
    assert_eq!(
        config["Volt"]["PlaybackHlsRootDir"],
        root.join("playback-hls").to_string_lossy().as_ref()
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn named_configuration_should_return_known_read_models() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        named_configuration_should_return_known_read_models_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn named_configuration_should_return_known_read_models_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app)?;
    let viewer_token = viewer_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let encoding = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration/encoding")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(encoding.status(), StatusCode::OK);
    let body = to_bytes(encoding.into_body(), usize::MAX).await?;
    let encoding_body: Value = serde_json::from_slice(&body)?;
    // Server folders are for administrators only.
    assert!(encoding_body.get("TranscodingTempPath").is_none());
    assert_eq!(encoding_body["HardwareAccelerationType"], "none");

    let metadata = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration/MetadataOptions/Default")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(metadata.status(), StatusCode::OK);
    let body = to_bytes(metadata.into_body(), usize::MAX).await?;
    let metadata_body: Value = serde_json::from_slice(&body)?;
    assert!(metadata_body["ItemType"].is_null());
    assert_eq!(
        metadata_body["DisabledMetadataFetchers"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    let missing = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration/not-real")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_writes_should_persist_and_merge_with_defaults() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        configuration_writes_should_persist_and_merge_with_defaults_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

async fn configuration_writes_should_persist_and_merge_with_defaults_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    exercise_configuration_write_persistence(app, root).await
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
        eprintln!("skipping PostgreSQL configuration smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_configuration_{}", uuid::Uuid::now_v7().simple());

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

async fn exercise_configuration_write_persistence(
    app: Arc<App>,
    root: &std::path::Path,
) -> Result<()> {
    let owner_token = owner_access_token(&app)?;
    let viewer_token = viewer_access_token(&app)?;
    let owner_actor = app.authenticate_access_token(&owner_token, false)?;
    let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(std::net::SocketAddr::from(
        ([127, 0, 0, 1], 8096),
    )));

    let forbidden = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({}))?))?,
        )
        .await?;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    for uri in [
        "/System/Configuration",
        "/System/Configuration/encoding",
        "/System/Configuration/Branding",
    ] {
        let unauthenticated = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED, "{uri}");

        let forbidden = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN, "{uri}");

        let missing_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(missing_body.status(), StatusCode::BAD_REQUEST, "{uri}");
    }

    let system_payload = json!({
        "ServerName": "Volt Lab",
        "UICulture": "en-GB",
        "EnableMetrics": false,
        "PluginRepositories": [
            {
                "Name": "Jellyfin Stable",
                "Url": "https://repo.jellyfin.org/releases/plugin/manifest-stable.json",
                "Enabled": true
            }
        ],
    });
    let response = post_json(
        router.clone(),
        "/System/Configuration",
        &owner_token,
        &system_payload,
    )
    .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let system = get_json(router.clone(), "/System/Configuration", &viewer_token).await?;
    assert_eq!(system["ServerName"], "Volt Lab");
    assert_eq!(system["UICulture"], "en-GB");
    assert_eq!(system["EnableMetrics"], false);
    assert_eq!(
        system["PluginRepositories"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        system["Volt"]["PlaybackHlsRootDir"],
        root.join("playback-hls").to_string_lossy().as_ref()
    );

    let owner_system = get_json(router.clone(), "/System/Configuration", &owner_token).await?;
    assert_eq!(
        owner_system["PluginRepositories"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        owner_system["PluginRepositories"][0]["Name"],
        "Jellyfin Stable"
    );
    assert_eq!(
        owner_system["PluginRepositories"][0]["Url"],
        "https://repo.jellyfin.org/releases/plugin/manifest-stable.json"
    );

    let repositories = get_json(router.clone(), "/Repositories", &owner_token).await?;
    assert_eq!(repositories.as_array().map(Vec::len), Some(1));
    assert_eq!(repositories[0]["Name"], "Jellyfin Stable");
    assert_eq!(repositories[0]["Enabled"], true);

    let encoding_payload = json!({
        "EnableThrottling": true,
        "ThrottleDelaySeconds": 7,
        "HardwareAccelerationType": "qsv",
        "HardwareDecodingCodecs": ["h264", "hevc", "vp9"],
        "EnableDecodingColorDepth10Hevc": false,
        "EnableDecodingColorDepth10Vp9": false,
        "EnableDecodingColorDepth10HevcRext": true,
        "EnableDecodingColorDepth12HevcRext": true,
    });
    let response = post_json(
        router.clone(),
        "/System/Configuration/encoding",
        &owner_token,
        &encoding_payload,
    )
    .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let encoding = get_json(
        router.clone(),
        "/System/Configuration/encoding",
        &viewer_token,
    )
    .await?;
    assert_eq!(encoding["EnableThrottling"], true);
    assert_eq!(encoding["ThrottleDelaySeconds"], 7);
    assert_eq!(encoding["HardwareAccelerationType"], "qsv");
    assert_eq!(
        encoding["HardwareDecodingCodecs"],
        json!(["h264", "hevc", "vp9"])
    );
    assert!(encoding.get("TranscodingTempPath").is_none());
    let owner_encoding =
        get_json(router.clone(), "/System/Configuration/encoding", &owner_token).await?;
    assert_eq!(
        owner_encoding["TranscodingTempPath"],
        root.join("playback-hls").to_string_lossy().as_ref()
    );
    let hardware_status = app.hardware_acceleration_status(&owner_actor)?;
    assert_eq!(
        hardware_status.policy_mode,
        HardwareAccelerationPolicyMode::ForceStack
    );
    assert_eq!(
        hardware_status.forced_stack_kind,
        Some(HardwareAccelerationStackKind::Qsv)
    );
    assert_eq!(
        hardware_status.decode_policy.hardware_decoding_codecs,
        vec!["h264".to_string(), "hevc".to_string(), "vp9".to_string()]
    );
    assert!(
        !hardware_status
            .decode_policy
            .enable_decoding_color_depth_10_hevc
    );
    assert!(
        !hardware_status
            .decode_policy
            .enable_decoding_color_depth_10_vp9
    );
    assert!(
        hardware_status
            .decode_policy
            .enable_decoding_color_depth_10_hevc_rext
    );
    assert!(
        hardware_status
            .decode_policy
            .enable_decoding_color_depth_12_hevc_rext
    );

    let branding_seed = json!({
        "SplashscreenLocation": "/keep-me",
        "LoginDisclaimer": "old disclaimer",
    });
    let response = post_json(
        router.clone(),
        "/System/Configuration/branding",
        &owner_token,
        &branding_seed,
    )
    .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let branding_payload = json!({
        "LoginDisclaimer": "Use nice headphones.",
        "CustomCss": ".login { color: #fff; }",
        "SplashscreenEnabled": true,
    });
    let response = post_json(
        router.clone(),
        "/System/Configuration/Branding",
        &owner_token,
        &branding_payload,
    )
    .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let branding = get_json(
        router.clone(),
        "/System/Configuration/branding",
        &viewer_token,
    )
    .await?;
    assert_eq!(branding["LoginDisclaimer"], "Use nice headphones.");
    assert_eq!(branding["CustomCss"], ".login { color: #fff; }");
    assert_eq!(branding["SplashscreenEnabled"], true);
    // The splashscreen's file location is a server path, shown to admins only.
    assert!(branding.get("SplashscreenLocation").is_none());

    let missing = post_json(
        router,
        "/System/Configuration/not-real",
        &owner_token,
        &json!({}),
    )
    .await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    Ok(())
}

async fn post_json(
    router: axum::Router,
    uri: &str,
    token: &str,
    value: &Value,
) -> Result<axum::response::Response> {
    Ok(router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(value)?))?,
        )
        .await?)
}

async fn get_json(router: axum::Router, uri: &str, token: &str) -> Result<Value> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
