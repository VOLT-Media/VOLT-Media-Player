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
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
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

#[tokio::test(flavor = "multi_thread")]
async fn live_tv_and_channels_should_report_absent_feature_surfaces() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        live_tv_channels_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL live tv/channels smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_live_tv_channels_{}",
        uuid::Uuid::now_v7().simple()
    );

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

async fn live_tv_channels_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "live-tv-channels-owner")?;
    let viewer_token = viewer_access_token(&app, "live-tv-channels-viewer")?;
    let server_id = app.installation_id()?;
    let router = router(app);

    let unauth = get_status(router.clone(), "/LiveTv/Info", None).await?;
    assert_eq!(unauth, StatusCode::UNAUTHORIZED);

    let info = get_json(router.clone(), "/LiveTv/Info", &token).await?;
    assert_eq!(info["IsEnabled"], false);
    assert_eq!(info["Services"].as_array().map(Vec::len), Some(0));
    assert_eq!(info["EnabledUsers"].as_array().map(Vec::len), Some(0));

    let live_channels = get_json(router.clone(), "/LiveTv/Channels?StartIndex=5", &token).await?;
    assert_empty_query_result(&live_channels, 5);

    let recordings = get_json(router.clone(), "/LiveTv/Recordings", &token).await?;
    assert_empty_query_result(&recordings, 0);

    let programs = get_json(router.clone(), "/LiveTv/Programs/Recommended", &token).await?;
    assert_empty_query_result(&programs, 0);

    let unauth_posted_programs =
        request_status(router.clone(), Method::POST, "/LiveTv/Programs", None).await?;
    assert_eq!(unauth_posted_programs, StatusCode::UNAUTHORIZED);

    let unauth_malformed_posted_programs = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/LiveTv/Programs")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        unauth_malformed_posted_programs.status(),
        StatusCode::UNAUTHORIZED
    );

    let missing_posted_programs_body = request_status(
        router.clone(),
        Method::POST,
        "/LiveTv/Programs",
        Some(&token),
    )
    .await?;
    assert_eq!(missing_posted_programs_body, StatusCode::BAD_REQUEST);

    let malformed_posted_programs = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/LiveTv/Programs")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(malformed_posted_programs.status(), StatusCode::BAD_REQUEST);

    let posted_programs = post_json(router.clone(), "/LiveTv/Programs", &token, &json!({})).await?;
    assert_empty_query_result(&posted_programs, 0);

    let timers = get_json(router.clone(), "/LiveTv/Timers", &token).await?;
    assert_empty_query_result(&timers, 0);

    let defaults = get_json(router.clone(), "/LiveTv/Timers/Defaults", &token).await?;
    assert!(defaults["Id"].is_null());
    assert_eq!(defaults["Type"], "SeriesTimer");
    assert_eq!(defaults["RecordAnyTime"].as_bool(), Some(true));
    assert_eq!(defaults["RecordNewOnly"].as_bool(), Some(true));
    assert_eq!(defaults["SkipEpisodesInLibrary"].as_bool(), Some(true));
    assert_eq!(defaults["RecordAnyChannel"].as_bool(), Some(false));
    assert_eq!(defaults["KeepUntil"].as_str(), Some("UntilDeleted"));
    assert_eq!(defaults["ServerId"].as_str(), Some(server_id.as_str()));
    assert_eq!(defaults["ServiceName"].as_str(), Some("Emby"));
    assert_eq!(
        defaults["StartDate"].as_str(),
        Some("0001-01-01T00:00:00.0000000Z")
    );
    assert_eq!(
        defaults["EndDate"].as_str(),
        Some("0001-01-01T00:00:00.0000000Z")
    );
    assert_eq!(
        defaults["ChannelId"].as_str(),
        Some("00000000-0000-0000-0000-000000000000")
    );
    assert_eq!(
        defaults["ParentBackdropImageTags"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(defaults["KeepUpTo"].as_i64(), Some(0));
    assert_eq!(defaults["Days"].as_array().map(Vec::len), Some(7));
    for nullable_field in [
        "ExternalId",
        "ExternalChannelId",
        "ChannelName",
        "ChannelPrimaryImageTag",
        "ProgramId",
        "ExternalProgramId",
        "Name",
        "Overview",
        "ParentBackdropItemId",
        "DayPattern",
        "ParentThumbItemId",
        "ParentThumbImageTag",
        "ParentPrimaryImageItemId",
        "ParentPrimaryImageTag",
    ] {
        assert!(defaults[nullable_field].is_null());
    }

    let viewer_create_timer =
        post_status(router.clone(), "/LiveTv/Timers", &viewer_token, &json!({})).await?;
    assert_eq!(viewer_create_timer, StatusCode::FORBIDDEN);

    let create_timer = post_status(router.clone(), "/LiveTv/Timers", &token, &json!({})).await?;
    assert_eq!(create_timer, StatusCode::NO_CONTENT);

    let update_timer = post_status(
        router.clone(),
        "/LiveTv/Timers/missing-timer",
        &token,
        &json!({}),
    )
    .await?;
    assert_eq!(update_timer, StatusCode::NO_CONTENT);

    let delete_timer = request_status(
        router.clone(),
        Method::DELETE,
        "/LiveTv/Timers/missing-timer",
        Some(&token),
    )
    .await?;
    assert_eq!(delete_timer, StatusCode::NO_CONTENT);

    let create_series_timer =
        post_status(router.clone(), "/LiveTv/SeriesTimers", &token, &json!({})).await?;
    assert_eq!(create_series_timer, StatusCode::NO_CONTENT);

    let update_series_timer = post_status(
        router.clone(),
        "/LiveTv/SeriesTimers/missing-series-timer",
        &token,
        &json!({}),
    )
    .await?;
    assert_eq!(update_series_timer, StatusCode::NO_CONTENT);

    let delete_series_timer = request_status(
        router.clone(),
        Method::DELETE,
        "/LiveTv/SeriesTimers/missing-series-timer",
        Some(&token),
    )
    .await?;
    assert_eq!(delete_series_timer, StatusCode::NO_CONTENT);

    let guide = get_json(router.clone(), "/LiveTv/GuideInfo", &token).await?;
    assert!(guide["StartDate"].is_string());
    assert!(guide["EndDate"].is_string());

    let listing_provider =
        get_json(router.clone(), "/LiveTv/ListingProviders/Default", &token).await?;
    assert_eq!(
        listing_provider["NewsCategories"].as_array().map(Vec::len),
        Some(4)
    );
    assert_eq!(listing_provider["EnableAllTuners"].as_bool(), Some(true));
    assert_eq!(
        listing_provider["EnabledTuners"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        listing_provider["ChannelMappings"].as_array().map(Vec::len),
        Some(0)
    );
    for nullable_field in [
        "Id",
        "Type",
        "Username",
        "Password",
        "ListingsId",
        "ZipCode",
        "Country",
        "Path",
        "MoviePrefix",
        "PreferredLanguage",
        "UserAgent",
    ] {
        assert!(listing_provider[nullable_field].is_null());
    }

    let tuner_types = get_json(router.clone(), "/LiveTv/TunerHosts/Types", &token).await?;
    assert_eq!(tuner_types.as_array().map(Vec::len), Some(0));

    let viewer_discover_tuners = get_status(
        router.clone(),
        "/LiveTv/Tuners/Discover",
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(viewer_discover_tuners, StatusCode::FORBIDDEN);

    let discovered_tuners = get_json(router.clone(), "/LiveTv/Tuners/Discover", &token).await?;
    assert_eq!(discovered_tuners.as_array().map(Vec::len), Some(0));

    let legacy_discovered_tuners =
        get_json(router.clone(), "/LiveTv/Tuners/Discvover", &token).await?;
    assert_eq!(legacy_discovered_tuners.as_array().map(Vec::len), Some(0));

    let schedules_direct_countries = get_json(
        router.clone(),
        "/LiveTv/ListingProviders/SchedulesDirect/Countries",
        &token,
    )
    .await?;
    assert_eq!(schedules_direct_countries.as_array().map(Vec::len), Some(0));

    let channel_mapping_options =
        get_json(router.clone(), "/LiveTv/ChannelMappingOptions", &token).await?;
    assert_eq!(
        channel_mapping_options["TunerChannels"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        channel_mapping_options["ProviderChannels"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        channel_mapping_options["Mappings"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(channel_mapping_options["ProviderName"].is_null());

    let add_listing_provider = post_status(
        router.clone(),
        "/LiveTv/ListingProviders",
        &token,
        &json!({}),
    )
    .await?;
    assert_eq!(add_listing_provider, StatusCode::NOT_FOUND);

    let delete_listing_provider = request_status(
        router.clone(),
        Method::DELETE,
        "/LiveTv/ListingProviders?id=missing",
        Some(&token),
    )
    .await?;
    assert_eq!(delete_listing_provider, StatusCode::NO_CONTENT);

    let channel_mapping = post_status(
        router.clone(),
        "/LiveTv/ChannelMappings",
        &token,
        &json!({
            "ProviderId": "missing-provider",
            "TunerChannelId": "missing-tuner-channel",
            "ProviderChannelId": "missing-provider-channel"
        }),
    )
    .await?;
    assert_eq!(channel_mapping, StatusCode::NOT_FOUND);

    let add_tuner_host =
        post_status(router.clone(), "/LiveTv/TunerHosts", &token, &json!({})).await?;
    assert_eq!(add_tuner_host, StatusCode::NOT_FOUND);

    let delete_tuner_host = request_status(
        router.clone(),
        Method::DELETE,
        "/LiveTv/TunerHosts?id=missing",
        Some(&token),
    )
    .await?;
    assert_eq!(delete_tuner_host, StatusCode::NO_CONTENT);

    let reset_tuner = post_status(
        router.clone(),
        "/LiveTv/Tuners/00000000-0000-0000-0000-000000000000/Reset",
        &token,
        &json!({}),
    )
    .await?;
    assert_eq!(reset_tuner, StatusCode::NO_CONTENT);

    let channels = get_json(router.clone(), "/Channels?StartIndex=2", &token).await?;
    assert_empty_query_result(&channels, 2);

    let features = get_json(router.clone(), "/Channels/Features", &token).await?;
    assert_eq!(features.as_array().map(Vec::len), Some(0));

    let latest = get_json(router.clone(), "/Channels/Items/Latest", &token).await?;
    assert_empty_query_result(&latest, 0);

    let channel_id = uuid::Uuid::now_v7();
    let channel_items = get_json(
        router.clone(),
        &format!("/Channels/{channel_id}/Items?StartIndex=3"),
        &token,
    )
    .await?;
    assert_empty_query_result(&channel_items, 3);

    let channel_features = get_status(
        router.clone(),
        &format!("/Channels/{channel_id}/Features"),
        Some(&token),
    )
    .await?;
    assert_eq!(channel_features, StatusCode::NOT_FOUND);

    let missing_live_recording_stream = get_status(
        router.clone(),
        &format!("/LiveTv/LiveRecordings/{channel_id}/stream"),
        Some(&token),
    )
    .await?;
    assert_eq!(missing_live_recording_stream, StatusCode::NOT_FOUND);

    let unauth_missing_live_recording_stream = get_status(
        router.clone(),
        &format!("/LiveTv/LiveRecordings/{channel_id}/stream"),
        None,
    )
    .await?;
    assert_eq!(unauth_missing_live_recording_stream, StatusCode::NOT_FOUND);

    let missing_live_stream_file = get_status(
        router.clone(),
        &format!("/LiveTv/LiveStreamFiles/{channel_id}/stream.ts"),
        Some(&token),
    )
    .await?;
    assert_eq!(missing_live_stream_file, StatusCode::NOT_FOUND);

    let unauth_missing_live_stream_file = get_status(
        router.clone(),
        &format!("/LiveTv/LiveStreamFiles/{channel_id}/stream.ts"),
        None,
    )
    .await?;
    assert_eq!(unauth_missing_live_stream_file, StatusCode::NOT_FOUND);

    let missing_program = get_status(
        router,
        &format!("/LiveTv/Programs/{channel_id}"),
        Some(&token),
    )
    .await?;
    assert_eq!(missing_program, StatusCode::NOT_FOUND);

    Ok(())
}

fn assert_empty_query_result(value: &Value, start_index: u64) {
    assert_eq!(value["TotalRecordCount"], 0);
    assert_eq!(value["StartIndex"], start_index);
    assert_eq!(value["Items"].as_array().map(Vec::len), Some(0));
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

async fn post_json(router: axum::Router, uri: &str, token: &str, value: &Value) -> Result<Value> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(value)?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn post_status(
    router: axum::Router,
    uri: &str,
    token: &str,
    value: &Value,
) -> Result<StatusCode> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(value)?))?,
        )
        .await?;
    Ok(response.status())
}

async fn get_status(router: axum::Router, uri: &str, token: Option<&str>) -> Result<StatusCode> {
    request_status(router, Method::GET, uri, token).await
}

async fn request_status(
    router: axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> Result<StatusCode> {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router.oneshot(request.body(Body::empty())?).await?;
    Ok(response.status())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
