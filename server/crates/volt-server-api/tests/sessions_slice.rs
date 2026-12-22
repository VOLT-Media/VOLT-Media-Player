use anyhow::{Context, Result, anyhow};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

fn assert_default_jellyfin_session_nullable_fields(session: &Value) {
    let session = session.as_object().expect("session should be an object");
    for field in [
        "PlayState",
        "AdditionalUsers",
        "LastPausedDate",
        "DeviceType",
        "NowPlayingItem",
        "NowViewingItem",
        "TranscodingInfo",
        "NowPlayingQueue",
        "PlaylistItemId",
        "UserPrimaryImageTag",
    ] {
        let Some(value) = session.get(field) else {
            panic!("missing {field}");
        };
        assert!(value.is_null(), "{field} should be null");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_should_return_current_session_and_accept_capabilities() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        sessions_capabilities_case(config, expected_engine).await
    })
    .await
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(test_config(temp.path()), DatastoreEngine::Sqlite).await?;

    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL sessions smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url).await?;
    let schema = format!("volt_api_sessions_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, DatastoreEngine::Postgres).await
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

async fn sessions_capabilities_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let server_id = app.installation_id()?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));
    let auth = authenticate_by_name(&router).await?;
    let token = auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing access token"))?;
    let session_id = auth["SessionInfo"]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing session id"))?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Sessions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let sessions: Value = serde_json::from_slice(&body)?;
    assert_eq!(sessions.as_array().map(Vec::len), Some(1));
    assert_eq!(sessions[0]["Id"].as_str(), Some(session_id));
    assert_eq!(sessions[0]["UserName"].as_str(), Some("owner"));
    assert_eq!(sessions[0]["ServerId"].as_str(), Some(server_id.as_str()));
    assert_eq!(sessions[0]["IsActive"], true);
    assert_default_jellyfin_session_nullable_fields(&sessions[0]);
    let user_id = sessions[0]["UserId"]
        .as_str()
        .ok_or_else(|| anyhow!("missing user id"))?;
    assert_eq!(
        sessions[0]["Capabilities"]["SupportsPersistentIdentifier"],
        true
    );
    assert_eq!(
        sessions[0]["Capabilities"]["PlayableMediaTypes"][0].as_str(),
        Some("Video")
    );

    let device_id = sessions[0]["DeviceId"]
        .as_str()
        .ok_or_else(|| anyhow!("missing device id"))?;
    let filtered = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Sessions?deviceId={device_id}&activeWithinSeconds=60"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(filtered.status(), StatusCode::OK);
    let filtered_body = to_bytes(filtered.into_body(), 64 * 1024).await?;
    let filtered_sessions: Value = serde_json::from_slice(&filtered_body)?;
    assert_eq!(filtered_sessions.as_array().map(Vec::len), Some(1));

    let capabilities = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities?playableMediaTypes=Video&playableMediaTypes=Audio&supportedCommands=Play&supportedCommands=Pause&supportsMediaControl=false")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(capabilities.status(), StatusCode::NO_CONTENT);

    let full_capabilities = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities/Full")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "playableMediaTypes": ["Video", "Audio"],
                    "supportedCommands": ["Play", "Pause"],
                    "supportsMediaControl": false,
                    "supportsPersistentIdentifier": true,
                    "deviceProfile": {
                        "Name": "Volt test profile"
                    },
                    "appStoreUrl": "https://example.invalid/volt",
                    "iconUrl": "https://example.invalid/volt.png"
                }))?))?,
        )
        .await?;
    assert_eq!(full_capabilities.status(), StatusCode::NO_CONTENT);

    let missing_full_capabilities_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities/Full")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_full_capabilities_body.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_full_capabilities_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities/Full")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        malformed_full_capabilities_body.status(),
        StatusCode::BAD_REQUEST
    );

    let reported = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Sessions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(reported.status(), StatusCode::OK);
    let reported_body = to_bytes(reported.into_body(), 64 * 1024).await?;
    let reported_sessions: Value = serde_json::from_slice(&reported_body)?;
    assert_eq!(
        reported_sessions[0]["Capabilities"]["PlayableMediaTypes"],
        json!(["Video", "Audio"])
    );
    assert_eq!(
        reported_sessions[0]["Capabilities"]["SupportedCommands"],
        json!(["Play", "Pause"])
    );
    assert_eq!(
        reported_sessions[0]["Capabilities"]["SupportsMediaControl"],
        false
    );
    assert_eq!(reported_sessions[0]["SupportsMediaControl"], false);
    assert_eq!(
        reported_sessions[0]["SupportedCommands"],
        json!(["Play", "Pause"])
    );
    assert_eq!(
        reported_sessions[0]["Capabilities"]["DeviceProfile"]["Name"],
        "Volt test profile"
    );
    assert_eq!(
        reported_sessions[0]["Capabilities"]["IconUrl"],
        "https://example.invalid/volt.png"
    );

    let devices = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(devices.status(), StatusCode::OK);
    let devices_body = to_bytes(devices.into_body(), 64 * 1024).await?;
    let devices: Value = serde_json::from_slice(&devices_body)?;
    assert_eq!(
        devices["Items"][0]["Capabilities"]["SupportedCommands"],
        json!(["Play", "Pause"])
    );
    assert_eq!(
        devices["Items"][0]["Capabilities"]["AppStoreUrl"],
        "https://example.invalid/volt"
    );

    let viewing = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Viewing?itemId=movie-one")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(viewing.status(), StatusCode::NO_CONTENT);

    let viewing_with_session = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Sessions/Viewing?sessionId={session_id}&itemId=movie-one"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(viewing_with_session.status(), StatusCode::NO_CONTENT);

    let missing_view_item = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Viewing")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_view_item.status(), StatusCode::BAD_REQUEST);

    for (method, uri) in [
        (
            Method::POST,
            format!("/Sessions/{session_id}/User/{user_id}"),
        ),
        (
            Method::DELETE,
            format!("/Sessions/{session_id}/User/{user_id}"),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    let invalid_session_user = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Sessions/not-a-session/User/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(invalid_session_user.status(), StatusCode::BAD_REQUEST);

    let invalid_user = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Sessions/{session_id}/User/not-a-user"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(invalid_user.status(), StatusCode::BAD_REQUEST);

    for uri in [
        format!("/Sessions/{session_id}/Viewing?itemType=Movie&itemId=movie-one"),
        format!("/Sessions/{session_id}/Viewing?itemType=Movie&itemName=Movie"),
        format!("/Sessions/{session_id}/Viewing?itemId=movie-one&itemName=Movie"),
        format!("/Sessions/{session_id}/Playing?playCommand=PlayNow"),
        format!("/Sessions/{session_id}/Playing?playCommand=Shuffle&itemIds=movie-one"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    for uri in [
        format!("/Sessions/{session_id}/Viewing?itemType=Movie&itemId=movie-one&itemName=Movie"),
        format!(
            "/Sessions/{session_id}/Playing?playCommand=PlayNow&itemIds=movie-one&itemIds=movie-two"
        ),
        format!("/Sessions/{session_id}/Playing/Seek?seekPositionTicks=10000000"),
        format!("/Sessions/{session_id}/System/DisplayContent"),
        format!("/Sessions/{session_id}/Command/DisplayContent"),
        format!("/Sessions/{session_id}/Command"),
        format!("/Sessions/{session_id}/Message"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    let logout = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Logout")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);

    let revoked = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Sessions")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        sessions_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn sessions_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    for (method, uri) in [
        (Method::GET, "/Sessions"),
        (Method::POST, "/Sessions/Viewing?itemId=movie-one"),
        (Method::POST, "/Sessions/Logout"),
        (Method::POST, "/Sessions/Capabilities"),
        (Method::POST, "/Sessions/Capabilities/Full"),
        (
            Method::POST,
            "/Sessions/00000000-0000-0000-0000-000000000000/Playing/Seek",
        ),
        (
            Method::POST,
            "/Sessions/00000000-0000-0000-0000-000000000000/Command",
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    let missing_full_capabilities_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities/Full")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_full_capabilities_body.status(),
        StatusCode::UNAUTHORIZED
    );

    let malformed_full_capabilities_body = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Sessions/Capabilities/Full")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        malformed_full_capabilities_body.status(),
        StatusCode::UNAUTHORIZED
    );

    Ok(())
}

async fn authenticate_by_name(router: &axum::Router) -> Result<Value> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="rest-device", Version="10.10.0""#,
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": "owner",
                    "Pw": "secret-password"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
