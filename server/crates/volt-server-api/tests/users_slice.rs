use anyhow::{Context, Result, anyhow};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

const JELLYFIN_DEFAULT_AUTH_PROVIDER_ID: &str =
    "Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider";
const JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID: &str =
    "Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider";

fn assert_jellyfin_guid(value: &str) {
    assert_eq!(value.len(), 32);
    assert!(value.chars().all(|ch| ch.is_ascii_hexdigit()));
}

fn assert_default_jellyfin_user_configuration(user: &Value) {
    assert_eq!(
        user["Configuration"],
        json!({
            "AudioLanguagePreference": null,
            "PlayDefaultAudioTrack": true,
            "SubtitleLanguagePreference": null,
            "DisplayMissingEpisodes": false,
            "GroupedFolders": [],
            "SubtitleMode": "Default",
            "DisplayCollectionsView": false,
            "EnableLocalPassword": false,
            "OrderedViews": [],
            "LatestItemsExcludes": [],
            "MyMediaExcludes": [],
            "HidePlayedInLatest": true,
            "RememberAudioSelections": true,
            "RememberSubtitleSelections": true,
            "EnableNextEpisodeAutoPlay": true,
            "CastReceiverId": null
        })
    );
}

fn assert_default_jellyfin_user_nullable_fields(user: &Value) {
    for nullable_default in [
        "PrimaryImageTag",
        "LastLoginDate",
        "LastActivityDate",
        "PrimaryImageAspectRatio",
    ] {
        assert!(
            matches!(user.get(nullable_default), Some(Value::Null)),
            "missing nullable Jellyfin user field {nullable_default}"
        );
    }
}

fn assert_default_jellyfin_policy_fields(policy: &Value) {
    assert_eq!(policy["EnableCollectionManagement"], false);
    assert_eq!(policy["EnableSubtitleManagement"], false);
    assert_eq!(policy["EnableLyricManagement"], false);
    assert_eq!(policy["EnableUserPreferenceAccess"], true);
    assert_eq!(policy["EnableLiveTvManagement"], true);
    assert_eq!(policy["EnableLiveTvAccess"], true);
    assert_eq!(policy["EnableContentDeletion"], false);
    assert_eq!(
        policy["SyncPlayAccess"].as_str(),
        Some("CreateAndJoinGroups")
    );

    for nullable_default in ["MaxParentalRating", "MaxParentalSubRating"] {
        assert!(
            matches!(policy.get(nullable_default), Some(Value::Null)),
            "missing nullable Jellyfin policy field {nullable_default}"
        );
    }

    for empty_array_default in [
        "BlockedTags",
        "AllowedTags",
        "AccessSchedules",
        "BlockUnratedItems",
        "EnableContentDeletionFromFolders",
        "EnabledDevices",
        "EnabledChannels",
        "EnabledFolders",
        "BlockedMediaFolders",
        "BlockedChannels",
    ] {
        assert_eq!(
            policy[empty_array_default],
            json!([]),
            "missing empty Jellyfin policy array {empty_array_default}"
        );
    }
}

fn assert_default_jellyfin_session_nullable_fields(session: &Value) {
    for nullable_default in [
        "PlayState",
        "AdditionalUsers",
        "Capabilities",
        "LastPausedDate",
        "DeviceType",
        "NowPlayingItem",
        "NowViewingItem",
        "TranscodingInfo",
        "NowPlayingQueue",
        "PlaylistItemId",
        "UserPrimaryImageTag",
    ] {
        assert!(
            matches!(session.get(nullable_default), Some(Value::Null)),
            "missing nullable Jellyfin session field {nullable_default}"
        );
    }
}

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "users-create-owner".to_string(),
            name: "Users Compat Owner".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;

    Ok(auth.access_token)
}

async fn post_malformed_json_status(
    router: Router,
    uri: impl AsRef<str>,
    token: Option<&str>,
) -> Result<StatusCode> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(uri.as_ref())
        .header(CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(request.body(Body::from("{"))?).await?;
    Ok(response.status())
}

fn postgres_url_with_search_path(base_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(base_url).context("invalid VOLT_TEST_POSTGRES_URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: std::future::Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(test_config(temp.path()), DatastoreEngine::Sqlite).await?;
    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let Some(base_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL users API smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let schema = format!("volt_api_users_{}", uuid::Uuid::now_v7().simple());
    let pool = sqlx::PgPool::connect(&base_url)
        .await
        .context("connect to postgres admin URL")?;
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&pool)
        .await
        .context("create postgres test schema")?;

    let result = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&base_url, &schema)?);
        case(config, DatastoreEngine::Postgres).await
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&pool)
    .await
    .context("drop postgres test schema")?;

    result
}

async fn authenticate_by_name(
    router: Router,
    username: &str,
    password: &str,
    device_id: &str,
) -> Result<(StatusCode, Value)> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    format!(
                        r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="{device_id}", Version="10.10.0""#
                    ),
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": username,
                    "Pw": password
                }))?))?,
        )
        .await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };

    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn authenticate_by_name_should_issue_jellyfin_result_and_bearer_token() -> Result<()> {
    run_datastore_case(authenticate_by_name_should_issue_jellyfin_result_and_bearer_token_case)
        .await
}

async fn authenticate_by_name_should_issue_jellyfin_result_and_bearer_token_case(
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
    let json: Value = serde_json::from_slice(&body)?;
    let token = json["AccessToken"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("missing access token"))?
        .to_string();

    // Jellyfin apps never renew their token, so it has to outlast an evening.
    let mut unverified = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    unverified.insecure_disable_signature_validation();
    unverified.validate_aud = false;
    let claims = jsonwebtoken::decode::<Value>(
        &token,
        &jsonwebtoken::DecodingKey::from_secret(b""),
        &unverified,
    )?
    .claims;
    let lifetime = claims["exp"].as_u64().unwrap_or(0) - claims["iat"].as_u64().unwrap_or(0);
    assert!(lifetime > 90 * 24 * 60 * 60, "the sign-in lasts {lifetime} seconds");
    let user_id = json["User"]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing user id"))?
        .to_string();

    assert_eq!(json["ServerId"].as_str(), Some(server_id.as_str()));
    assert_jellyfin_guid(&user_id);
    assert_eq!(json["User"]["Name"].as_str(), Some("owner"));
    assert_eq!(json["User"]["ServerId"].as_str(), Some(server_id.as_str()));
    assert_eq!(json["User"]["Policy"]["IsAdministrator"], true);
    assert_eq!(json["User"]["Policy"]["EnableMediaPlayback"], true);
    assert_eq!(
        json["User"]["Policy"]["AuthenticationProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_AUTH_PROVIDER_ID)
    );
    assert_eq!(
        json["User"]["Policy"]["PasswordResetProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID)
    );
    assert_default_jellyfin_user_configuration(&json["User"]);
    assert_default_jellyfin_user_nullable_fields(&json["User"]);
    assert_default_jellyfin_session_nullable_fields(&json["SessionInfo"]);
    assert_eq!(json["SessionInfo"]["Client"].as_str(), Some("Jellyfin Web"));
    assert_eq!(json["SessionInfo"]["DeviceName"].as_str(), Some("Firefox"));
    assert_eq!(
        json["SessionInfo"]["DeviceId"].as_str(),
        Some("rest-device")
    );
    assert_eq!(
        json["SessionInfo"]["ApplicationVersion"].as_str(),
        Some("10.10.0")
    );
    assert_eq!(
        json["SessionInfo"]["ServerId"].as_str(),
        Some(server_id.as_str())
    );
    assert_eq!(json["SessionInfo"]["IsActive"], true);
    assert_eq!(
        json["SessionInfo"]["UserId"].as_str(),
        Some(user_id.as_str())
    );

    let current_user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users/Me")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(current_user_response.status(), StatusCode::OK);
    let current_user_body = to_bytes(current_user_response.into_body(), 64 * 1024).await?;
    let current_user: Value = serde_json::from_slice(&current_user_body)?;
    assert_eq!(current_user["Name"].as_str(), Some("owner"));
    assert_eq!(current_user["ServerId"].as_str(), Some(server_id.as_str()));
    assert_default_jellyfin_user_configuration(&current_user);
    assert_eq!(current_user["Policy"]["IsAdministrator"], true);
    assert_eq!(
        current_user["Policy"]["AuthenticationProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_AUTH_PROVIDER_ID)
    );

    let users_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users?isHidden=false&isDisabled=false")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(users_response.status(), StatusCode::OK);
    let users_body = to_bytes(users_response.into_body(), 64 * 1024).await?;
    let users: Value = serde_json::from_slice(&users_body)?;
    assert_eq!(users.as_array().map(Vec::len), Some(1));
    assert_eq!(users[0]["Id"].as_str(), Some(user_id.as_str()));
    assert_eq!(users[0]["Name"].as_str(), Some("owner"));
    assert_default_jellyfin_user_configuration(&users[0]);

    let user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(user_response.status(), StatusCode::OK);
    let user_body = to_bytes(user_response.into_body(), 64 * 1024).await?;
    let user: Value = serde_json::from_slice(&user_body)?;
    assert_eq!(user["Id"].as_str(), Some(user_id.as_str()));
    assert_eq!(user["Name"].as_str(), Some("owner"));
    assert_default_jellyfin_user_configuration(&user);

    let endpoint_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Endpoint")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(endpoint_response.status(), StatusCode::OK);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn users_routes_should_protect_private_list_and_expose_public_users() -> Result<()> {
    run_datastore_case(users_routes_should_protect_private_list_and_expose_public_users_case).await
}

async fn users_routes_should_protect_private_list_and_expose_public_users_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users/Me")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let private_list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(private_list_response.status(), StatusCode::UNAUTHORIZED);

    let public_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users/Public")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(public_response.status(), StatusCode::OK);
    let public_body = to_bytes(public_response.into_body(), 64 * 1024).await?;
    let public_users: Value = serde_json::from_slice(&public_body)?;
    // Nobody is signed in yet, so it must not say who has an account.
    assert_eq!(public_users, json!([]));

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_passwords_from_a_stranger_should_not_lock_the_member_out() -> Result<()> {
    run_datastore_case(stranger_lockout_case).await
}

async fn stranger_lockout_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    let sign_in = async |address: &str, device: &str, password: &str| -> Result<StatusCode> {
        Ok(router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Users/AuthenticateByName")
                    .header(CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", address)
                    .header(
                        AUTHORIZATION,
                        format!(
                            "MediaBrowser Client=\"Test\", Device=\"Test\", DeviceId=\"{device}\", Version=\"1\""
                        ),
                    )
                    .body(Body::from(serde_json::to_vec(
                        &json!({ "Username": "owner", "Pw": password }),
                    )?))?,
            )
            .await?
            .status())
    };

    assert_eq!(sign_in("198.51.100.4", "owners-phone", "secret-password").await?, StatusCode::OK);
    for _ in 0..10 {
        assert_eq!(sign_in("203.0.113.9", "stranger", "wrong").await?, StatusCode::UNAUTHORIZED);
    }
    // The stranger has to wait, even with the right password.
    assert_eq!(
        sign_in("203.0.113.9", "stranger", "secret-password").await?,
        StatusCode::UNAUTHORIZED
    );
    // The member does not: not on a new device, nor on their own behind that address.
    assert_eq!(sign_in("198.51.100.4", "new-tablet", "secret-password").await?, StatusCode::OK);
    assert_eq!(sign_in("203.0.113.9", "owners-phone", "secret-password").await?, StatusCode::OK);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn authenticate_user_route_should_issue_jellyfin_result_for_user_id() -> Result<()> {
    run_datastore_case(authenticate_user_route_case).await
}

async fn authenticate_user_route_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "users-auth-owner".to_string(),
            name: "Users Auth Owner".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner_id = auth.viewer.profile.id.to_string();
    let owner_jellyfin_id = owner_id.replace('-', "");
    let server_id = app.installation_id()?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{owner_id}/Authenticate?pw=secret-password"))
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="legacy-auth-device", Version="10.10.0""#,
                )
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_jellyfin_guid(&owner_jellyfin_id);
    assert_eq!(
        json["User"]["Id"].as_str(),
        Some(owner_jellyfin_id.as_str())
    );
    assert_eq!(json["User"]["Name"].as_str(), Some("owner"));
    assert_eq!(json["ServerId"].as_str(), Some(server_id.as_str()));
    assert_eq!(
        json["SessionInfo"]["UserId"].as_str(),
        Some(owner_jellyfin_id.as_str())
    );
    assert_eq!(
        json["SessionInfo"]["DeviceId"].as_str(),
        Some("legacy-auth-device")
    );

    let bad_password_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{owner_id}/Authenticate?pw=wrong-password"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_password_response.status(), StatusCode::UNAUTHORIZED);

    let missing_password_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{owner_id}/Authenticate"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_password_response.status(), StatusCode::BAD_REQUEST);

    let invalid_user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/not-a-user-id/Authenticate?pw=secret-password")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(invalid_user_response.status(), StatusCode::BAD_REQUEST);

    let missing_user_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Users/{}/Authenticate?pw=secret-password",
                    uuid::Uuid::now_v7()
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_user_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn user_creation_should_create_jellyfin_user() -> Result<()> {
    run_datastore_case(user_creation_case).await
}

async fn user_creation_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(app.as_ref())?;
    let server_id = app.installation_id()?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let unauthenticated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "viewer",
                    "Password": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

    let unauthenticated_empty_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_response =
        post_malformed_json_status(router.clone(), "/Users/New", None).await?;
    assert_eq!(unauthenticated_malformed_response, StatusCode::UNAUTHORIZED);

    let missing_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body_response.status(), StatusCode::BAD_REQUEST);

    let malformed_body_response =
        post_malformed_json_status(router.clone(), "/Users/New", Some(&token)).await?;
    assert_eq!(malformed_body_response, StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "name": "viewer",
                    "password": "viewer-password"
                }))?))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&body)?;
    let user_id = created["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing created user id"))?
        .to_string();
    assert_jellyfin_guid(&user_id);

    assert_eq!(created["Name"].as_str(), Some("viewer"));
    assert_eq!(created["ServerId"].as_str(), Some(server_id.as_str()));
    assert_eq!(created["Policy"]["IsAdministrator"], false);
    assert_eq!(created["Policy"]["EnableMediaPlayback"], true);
    assert_eq!(
        created["Policy"]["AuthenticationProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_AUTH_PROVIDER_ID)
    );
    assert_default_jellyfin_user_configuration(&created);

    let user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(user_response.status(), StatusCode::OK);
    let user_body = to_bytes(user_response.into_body(), 64 * 1024).await?;
    let user: Value = serde_json::from_slice(&user_body)?;
    assert_eq!(user["Id"].as_str(), Some(user_id.as_str()));
    assert_eq!(user["Name"].as_str(), Some("viewer"));
    assert_default_jellyfin_user_configuration(&user);

    let auth_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="viewer-device", Version="10.10.0""#,
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": "viewer",
                    "Pw": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(auth_response.status(), StatusCode::OK);
    let auth_body = to_bytes(auth_response.into_body(), 64 * 1024).await?;
    let auth: Value = serde_json::from_slice(&auth_body)?;
    assert_eq!(auth["User"]["Id"].as_str(), Some(user_id.as_str()));
    assert_eq!(
        auth["SessionInfo"]["UserId"].as_str(),
        Some(user_id.as_str())
    );
    assert_eq!(auth["User"]["Name"].as_str(), Some("viewer"));
    assert_default_jellyfin_user_configuration(&auth["User"]);

    let blank_password_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "missing-password",
                    "Password": " "
                }))?))?,
        )
        .await?;
    assert_eq!(blank_password_response.status(), StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn user_delete_should_remove_jellyfin_user() -> Result<()> {
    run_datastore_case(user_delete_case).await
}

async fn user_delete_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(app.as_ref())?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let create_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "delete-viewer",
                    "Password": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(create_response.status(), StatusCode::OK);
    let create_body = to_bytes(create_response.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&create_body)?;
    let user_id = created["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing delete user id"))?
        .to_string();

    let (viewer_status, viewer_auth) = authenticate_by_name(
        router.clone(),
        "delete-viewer",
        "viewer-password",
        "delete-device",
    )
    .await?;
    assert_eq!(viewer_status, StatusCode::OK);
    let viewer_token = viewer_auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing delete-viewer token"))?
        .to_string();

    let unauthenticated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

    let forbidden_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden_response.status(), StatusCode::FORBIDDEN);

    let delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);

    let user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(user_response.status(), StatusCode::NOT_FOUND);

    let current_user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users/Me")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(current_user_response.status(), StatusCode::UNAUTHORIZED);

    let (deleted_auth_status, _) = authenticate_by_name(
        router.clone(),
        "delete-viewer",
        "viewer-password",
        "delete-after",
    )
    .await?;
    assert_eq!(deleted_auth_status, StatusCode::UNAUTHORIZED);

    let second_delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(second_delete_response.status(), StatusCode::NOT_FOUND);

    let owner_id_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Users/Me")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(owner_id_response.status(), StatusCode::OK);
    let owner_body = to_bytes(owner_id_response.into_body(), 64 * 1024).await?;
    let owner: Value = serde_json::from_slice(&owner_body)?;
    let owner_id = owner["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing owner id"))?
        .to_string();

    let last_admin_delete_response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{owner_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(last_admin_delete_response.status(), StatusCode::FORBIDDEN);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn user_update_should_rename_jellyfin_user() -> Result<()> {
    run_datastore_case(user_update_case).await
}

async fn user_update_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(app.as_ref())?;
    let owner_actor = app.authenticate_access_token(&token, false)?;
    let owner_id = owner_actor
        .user_id()
        .ok_or_else(|| anyhow!("missing owner id"))?
        .to_string();
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let create_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "rename-viewer",
                    "Password": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(create_response.status(), StatusCode::OK);
    let create_body = to_bytes(create_response.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&create_body)?;
    let user_id = created["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing rename user id"))?
        .to_string();

    let unauthenticated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "ignored-rename"
                }))?))?,
        )
        .await?;
    assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

    let unauthenticated_empty_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_response =
        post_malformed_json_status(router.clone(), format!("/Users/{user_id}"), None).await?;
    assert_eq!(unauthenticated_malformed_response, StatusCode::UNAUTHORIZED);

    let missing_legacy_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_legacy_body_response.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_legacy_body_response =
        post_malformed_json_status(router.clone(), format!("/Users/{user_id}"), Some(&token))
            .await?;
    assert_eq!(malformed_legacy_body_response, StatusCode::BAD_REQUEST);

    let missing_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users?userId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body_response.status(), StatusCode::BAD_REQUEST);

    let malformed_body_response = post_malformed_json_status(
        router.clone(),
        format!("/Users?userId={user_id}"),
        Some(&token),
    )
    .await?;
    assert_eq!(malformed_body_response, StatusCode::BAD_REQUEST);

    let legacy_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "renamed-viewer",
                    "Configuration": {
                        "AudioLanguagePreference": "en"
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(legacy_response.status(), StatusCode::NO_CONTENT);

    let renamed_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(renamed_response.status(), StatusCode::OK);
    let renamed_body = to_bytes(renamed_response.into_body(), 64 * 1024).await?;
    let renamed_user: Value = serde_json::from_slice(&renamed_body)?;
    assert_eq!(renamed_user["Name"].as_str(), Some("renamed-viewer"));

    let (old_name_status, _) = authenticate_by_name(
        router.clone(),
        "rename-viewer",
        "viewer-password",
        "old-name",
    )
    .await?;
    assert_eq!(old_name_status, StatusCode::UNAUTHORIZED);

    let query_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users?userId={user_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "name": "query-renamed-viewer",
                    "configuration": {}
                }))?))?,
        )
        .await?;
    assert_eq!(query_response.status(), StatusCode::NO_CONTENT);

    let (new_name_status, auth) = authenticate_by_name(
        router.clone(),
        "query-renamed-viewer",
        "viewer-password",
        "new-name",
    )
    .await?;
    assert_eq!(new_name_status, StatusCode::OK);
    assert_eq!(auth["User"]["Id"].as_str(), Some(user_id.as_str()));
    let viewer_token = auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing viewer token"))?
        .to_string();

    let unauthenticated_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Configuration")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "AudioLanguagePreference": "en"
                }))?))?,
        )
        .await?;
    assert_eq!(
        unauthenticated_configuration_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_empty_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_configuration_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_configuration_response =
        post_malformed_json_status(router.clone(), "/Users/Configuration", None).await?;
    assert_eq!(
        unauthenticated_malformed_configuration_response,
        StatusCode::UNAUTHORIZED
    );

    let missing_legacy_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Configuration"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_legacy_configuration_response.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_legacy_configuration_response = post_malformed_json_status(
        router.clone(),
        format!("/Users/{user_id}/Configuration"),
        Some(&token),
    )
    .await?;
    assert_eq!(
        malformed_legacy_configuration_response,
        StatusCode::BAD_REQUEST
    );

    let missing_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/Configuration?userId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_configuration_response.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_configuration_response = post_malformed_json_status(
        router.clone(),
        format!("/Users/Configuration?userId={user_id}"),
        Some(&token),
    )
    .await?;
    assert_eq!(malformed_configuration_response, StatusCode::BAD_REQUEST);

    let legacy_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Configuration"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "AudioLanguagePreference": "en",
                    "SubtitleLanguagePreference": "en"
                }))?))?,
        )
        .await?;
    assert_eq!(
        legacy_configuration_response.status(),
        StatusCode::NO_CONTENT
    );

    let self_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Configuration")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "DisplayMissingEpisodes": false
                }))?))?,
        )
        .await?;
    assert_eq!(self_configuration_response.status(), StatusCode::NO_CONTENT);

    let forbidden_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/Configuration?userId={owner_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::from(serde_json::to_vec(&json!({}))?))?,
        )
        .await?;
    assert_eq!(
        forbidden_configuration_response.status(),
        StatusCode::FORBIDDEN
    );

    let missing_configuration_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{}/Configuration", uuid::Uuid::now_v7()))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({}))?))?,
        )
        .await?;
    assert_eq!(
        missing_configuration_response.status(),
        StatusCode::NOT_FOUND
    );

    let missing_name_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Configuration": {}
                }))?))?,
        )
        .await?;
    assert_eq!(missing_name_response.status(), StatusCode::BAD_REQUEST);

    let missing_user_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{}", uuid::Uuid::now_v7()))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "missing-user"
                }))?))?,
        )
        .await?;
    assert_eq!(missing_user_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn user_policy_should_update_jellyfin_policy_fields() -> Result<()> {
    run_datastore_case(user_policy_update_case).await
}

async fn user_policy_update_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(app.as_ref())?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let create_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "policy-viewer",
                    "Password": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(create_response.status(), StatusCode::OK);
    let create_body = to_bytes(create_response.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&create_body)?;
    let user_id = created["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing policy user id"))?
        .to_string();

    let unauthenticated_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "EnableRemoteAccess": false
                }))?))?,
        )
        .await?;
    assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

    let unauthenticated_empty_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_response =
        post_malformed_json_status(router.clone(), format!("/Users/{user_id}/Policy"), None)
            .await?;
    assert_eq!(unauthenticated_malformed_response, StatusCode::UNAUTHORIZED);

    let missing_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body_response.status(), StatusCode::BAD_REQUEST);

    let malformed_body_response = post_malformed_json_status(
        router.clone(),
        format!("/Users/{user_id}/Policy"),
        Some(&token),
    )
    .await?;
    assert_eq!(malformed_body_response, StatusCode::BAD_REQUEST);

    let missing_provider_ids_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "EnableRemoteAccess": false
                }))?))?,
        )
        .await?;
    assert_eq!(
        missing_provider_ids_response.status(),
        StatusCode::BAD_REQUEST
    );

    let policy_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "enableRemoteAccess": false,
                    "enableMediaPlayback": false,
                    "enablePlaybackRemuxing": false,
                    "enableAudioPlaybackTranscoding": false,
                    "enableVideoPlaybackTranscoding": false,
                    "enableSyncTranscoding": false,
                    "enableMediaConversion": false,
                    "enableContentDownloading": false,
                    "enablePublicSharing": false,
                    "maxActiveSessions": 3,
                    "authenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                    "passwordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                }))?))?,
        )
        .await?;
    assert_eq!(policy_response.status(), StatusCode::NO_CONTENT);

    let user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(user_response.status(), StatusCode::OK);
    let user_body = to_bytes(user_response.into_body(), 64 * 1024).await?;
    let user: Value = serde_json::from_slice(&user_body)?;
    assert_eq!(user["Policy"]["EnableRemoteAccess"], false);
    assert_eq!(user["Policy"]["EnableMediaPlayback"], false);
    assert_eq!(user["Policy"]["EnablePlaybackRemuxing"], false);
    assert_eq!(user["Policy"]["EnableAudioPlaybackTranscoding"], false);
    assert_eq!(user["Policy"]["EnableVideoPlaybackTranscoding"], false);
    assert_eq!(user["Policy"]["EnableSyncTranscoding"], false);
    assert_eq!(user["Policy"]["EnableContentDownloading"], false);
    assert_eq!(user["Policy"]["EnablePublicSharing"], false);
    assert_eq!(user["Policy"]["MaxActiveSessions"], 3);
    assert_eq!(
        user["Policy"]["AuthenticationProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_AUTH_PROVIDER_ID)
    );
    assert_eq!(
        user["Policy"]["PasswordResetProviderId"].as_str(),
        Some(JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID)
    );
    assert_default_jellyfin_policy_fields(&user["Policy"]);

    // Library access is shown as it is, and an admin app can change it.
    for all in [false, true] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/Users/{user_id}/Policy"))
                    .header(CONTENT_TYPE, "application/json")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from(serde_json::to_vec(&json!({
                        "EnableAllFolders": all,
                        "EnabledFolders": [],
                        "AuthenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                        "PasswordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                    }))?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Users/{user_id}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        let user: Value = serde_json::from_slice(&to_bytes(response.into_body(), 65536).await?)?;
        assert_eq!(user["Policy"]["EnableAllFolders"], all);
    }

    let promote_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "IsAdministrator": true,
                    "AuthenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                    "PasswordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                }))?))?,
        )
        .await?;
    assert_eq!(promote_response.status(), StatusCode::NO_CONTENT);

    let disable_admin_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "IsDisabled": true,
                    "AuthenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                    "PasswordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                }))?))?,
        )
        .await?;
    assert_eq!(disable_admin_response.status(), StatusCode::FORBIDDEN);

    let demote_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "IsAdministrator": false,
                    "AuthenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                    "PasswordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                }))?))?,
        )
        .await?;
    assert_eq!(demote_response.status(), StatusCode::NO_CONTENT);

    let disable_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Policy"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "IsDisabled": true,
                    "AuthenticationProviderId": JELLYFIN_DEFAULT_AUTH_PROVIDER_ID,
                    "PasswordResetProviderId": JELLYFIN_DEFAULT_PASSWORD_RESET_PROVIDER_ID
                }))?))?,
        )
        .await?;
    assert_eq!(disable_response.status(), StatusCode::NO_CONTENT);

    let disabled_user_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(disabled_user_response.status(), StatusCode::OK);
    let disabled_user_body = to_bytes(disabled_user_response.into_body(), 64 * 1024).await?;
    let disabled_user: Value = serde_json::from_slice(&disabled_user_body)?;
    assert_eq!(disabled_user["Policy"]["IsAdministrator"], false);
    assert_eq!(disabled_user["Policy"]["IsDisabled"], true);

    let auth_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="disabled-device", Version="10.10.0""#,
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": "policy-viewer",
                    "Pw": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(auth_response.status(), StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn user_password_should_update_self_and_admin_target() -> Result<()> {
    run_datastore_case(user_password_update_case).await
}

async fn user_password_update_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(app.as_ref())?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let create_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/New")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "password-viewer",
                    "Password": "viewer-password"
                }))?))?,
        )
        .await?;
    assert_eq!(create_response.status(), StatusCode::OK);
    let create_body = to_bytes(create_response.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&create_body)?;
    let viewer_id = created["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing password user id"))?
        .to_string();

    let bad_current_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Password")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "currentPw": "wrong-password",
                    "newPw": "owner-new-password"
                }))?))?,
        )
        .await?;
    assert_eq!(bad_current_response.status(), StatusCode::FORBIDDEN);

    let self_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Password")
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "currentPw": "secret-password",
                    "newPw": "owner-new-password"
                }))?))?,
        )
        .await?;
    assert_eq!(self_response.status(), StatusCode::NO_CONTENT);

    let (old_owner_status, _) =
        authenticate_by_name(router.clone(), "owner", "secret-password", "owner-old").await?;
    assert_eq!(old_owner_status, StatusCode::UNAUTHORIZED);

    let (owner_status, owner_auth) =
        authenticate_by_name(router.clone(), "owner", "owner-new-password", "owner-new").await?;
    assert_eq!(owner_status, StatusCode::OK);
    let owner_token = owner_auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing owner access token after password change"))?
        .to_string();
    let owner_id = owner_auth["User"]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("missing owner id after password change"))?
        .to_string();

    let unauthenticated_password_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/Password")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_password_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_password_response =
        post_malformed_json_status(router.clone(), "/Users/Password", None).await?;
    assert_eq!(
        unauthenticated_malformed_password_response,
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_legacy_password_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{viewer_id}/Password"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_legacy_password_response.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_malformed_legacy_password_response =
        post_malformed_json_status(router.clone(), format!("/Users/{viewer_id}/Password"), None)
            .await?;
    assert_eq!(
        unauthenticated_malformed_legacy_password_response,
        StatusCode::UNAUTHORIZED
    );

    let missing_password_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/Password?userId={viewer_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_password_body_response.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_password_body_response = post_malformed_json_status(
        router.clone(),
        format!("/Users/Password?userId={viewer_id}"),
        Some(&owner_token),
    )
    .await?;
    assert_eq!(malformed_password_body_response, StatusCode::BAD_REQUEST);

    let missing_legacy_password_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{viewer_id}/Password"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        missing_legacy_password_body_response.status(),
        StatusCode::BAD_REQUEST
    );

    let malformed_legacy_password_body_response = post_malformed_json_status(
        router.clone(),
        format!("/Users/{viewer_id}/Password"),
        Some(&owner_token),
    )
    .await?;
    assert_eq!(
        malformed_legacy_password_body_response,
        StatusCode::BAD_REQUEST
    );

    let admin_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{viewer_id}/Password"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "newPw": "viewer-new-password"
                }))?))?,
        )
        .await?;
    assert_eq!(admin_response.status(), StatusCode::NO_CONTENT);

    let (old_viewer_status, _) = authenticate_by_name(
        router.clone(),
        "password-viewer",
        "viewer-password",
        "viewer-old",
    )
    .await?;
    assert_eq!(old_viewer_status, StatusCode::UNAUTHORIZED);

    let (viewer_status, viewer_auth) = authenticate_by_name(
        router.clone(),
        "password-viewer",
        "viewer-new-password",
        "viewer-new",
    )
    .await?;
    assert_eq!(viewer_status, StatusCode::OK);
    let viewer_token = viewer_auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing viewer access token after password change"))?
        .to_string();

    let own_change = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{viewer_id}/Password"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "currentPw": "viewer-new-password",
                    "newPw": "viewer-own-password"
                }))?))?,
        )
        .await?;
    assert_eq!(own_change.status(), StatusCode::NO_CONTENT);
    let (_, viewer_auth) = authenticate_by_name(
        router.clone(),
        "password-viewer",
        "viewer-own-password",
        "viewer-new",
    )
    .await?;
    let viewer_token = viewer_auth["AccessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("missing viewer access token after their own change"))?
        .to_string();

    // A password that is too easy is the sender's to fix, whoever it is for.
    let viewer_password = format!("/Users/{viewer_id}/Password");
    for (uri, token, body) in [
        (
            "/Users/Password",
            &viewer_token,
            json!({ "currentPw": "viewer-own-password", "newPw": "password1" }),
        ),
        (&viewer_password, &owner_token, json!({ "newPw": "Password-Viewer" })),
        ("/Users/New", &owner_token, json!({ "Name": "sam", "Password": "12345678" })),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from(serde_json::to_vec(&body)?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
        let message = to_bytes(response.into_body(), 64 * 1024).await?;
        assert!(message.starts_with(b"That password is easy to guess."), "{uri}");
    }

    let forbidden_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/Password?userId={owner_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "newPw": "attempted-owner-password"
                }))?))?,
        )
        .await?;
    assert_eq!(forbidden_response.status(), StatusCode::FORBIDDEN);

    let reset_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/Password?userId={viewer_id}"))
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::from(serde_json::to_vec(&json!({
                    "resetPassword": true
                }))?))?,
        )
        .await?;
    assert_eq!(reset_response.status(), StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn forgot_password_routes_should_return_jellyfin_shapes() -> Result<()> {
    run_datastore_case(forgot_password_routes_should_return_jellyfin_shapes_case).await
}

async fn forgot_password_routes_should_return_jellyfin_shapes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/ForgotPassword")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "EnteredUsername": "owner"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let result: Value = serde_json::from_slice(&body)?;
    assert_eq!(result["Action"], "ContactAdmin");
    assert_eq!(result["PinFile"], Value::Null);
    assert_eq!(result["PinExpirationDate"], Value::Null);

    let pin_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/ForgotPassword/Pin")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Pin": "1234"
                }))?))?,
        )
        .await?;
    assert_eq!(pin_response.status(), StatusCode::OK);
    let pin_body = to_bytes(pin_response.into_body(), 64 * 1024).await?;
    let pin_result: Value = serde_json::from_slice(&pin_body)?;
    assert_eq!(pin_result["Success"], false);
    assert_eq!(pin_result["UsersReset"].as_array().map(Vec::len), Some(0));

    let bad_response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/ForgotPassword")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "EnteredUsername": " "
                }))?))?,
        )
        .await?;
    assert_eq!(bad_response.status(), StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn authenticate_by_name_should_reject_bad_password() -> Result<()> {
    run_datastore_case(authenticate_by_name_should_reject_bad_password_case).await
}

async fn authenticate_by_name_should_reject_bad_password_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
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
                    "Pw": "wrong-password"
                }))?))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    Ok(())
}
