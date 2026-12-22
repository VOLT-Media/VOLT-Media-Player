use std::{future::Future, sync::Arc};

use anyhow::{Context, Result, anyhow};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::ids::{MovieId, UserId};
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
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

#[tokio::test(flavor = "multi_thread")]
async fn playlist_routes_should_create_update_and_mutate_items() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        playlist_routes_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL playlist smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_playlists_{}", uuid::Uuid::now_v7().simple());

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

async fn playlist_routes_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app, "playlist-compat")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    let first_item_id = MovieId::new().to_string();
    let second_item_id = MovieId::new().to_string();
    let third_item_id = MovieId::new().to_string();

    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Playlists")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let unauth_malformed_create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Playlists")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(unauth_malformed_create.status(), StatusCode::UNAUTHORIZED);

    let auth_malformed_create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Playlists")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(auth_malformed_create.status(), StatusCode::BAD_REQUEST);

    let share_user_id = UserId::new().to_string();
    let create = post_json(
        router.clone(),
        "/Playlists",
        &owner_token,
        json!({
            "name": "Road Trip",
            "ids": [first_item_id],
            "users": [
                {
                    "userId": share_user_id,
                    "canEdit": false
                }
            ]
        }),
    )
    .await?;
    assert_eq!(create.status(), StatusCode::OK);
    let create_json = response_json(create).await?;
    let playlist_id = create_json["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist create should return Id"))?
        .to_string();

    let unauth_update_empty_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Playlists/{playlist_id}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_update_empty_body.status(), StatusCode::UNAUTHORIZED);

    let auth_update_empty_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Playlists/{playlist_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(auth_update_empty_body.status(), StatusCode::BAD_REQUEST);

    let update = post_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}"),
        &owner_token,
        json!({
            "name": "Road Trip Updated",
            "ids": [first_item_id],
            "isPublic": false,
            "users": [
                {
                    "userId": share_user_id,
                    "canEdit": false
                }
            ]
        }),
    )
    .await?;
    assert_eq!(update.status(), StatusCode::NO_CONTENT);

    let playlist = get_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}"),
        &owner_token,
    )
    .await?;
    assert_eq!(playlist["OpenAccess"], false);
    assert_eq!(playlist["ItemIds"][0], first_item_id);

    let query_create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Playlists?name=QueryOnly&ids={first_item_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(query_create.status(), StatusCode::OK);
    let query_create_json = response_json(query_create).await?;
    let query_playlist_id = query_create_json["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("query playlist create should return Id"))?
        .to_string();
    let query_playlist = get_json(
        router.clone(),
        &format!("/Playlists/{query_playlist_id}"),
        &owner_token,
    )
    .await?;
    assert_eq!(query_playlist["OpenAccess"], false);

    let add = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Playlists/{playlist_id}/Items?Ids={second_item_id}&Ids={third_item_id}&Position=0"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(add.status(), StatusCode::NO_CONTENT);

    let items = get_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}/Items"),
        &owner_token,
    )
    .await?;
    assert_eq!(items["TotalRecordCount"], 3);
    let moved_item_id = items["Items"][0]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist item should include Id"))?
        .to_string();
    let moved_entry_id = items["Items"][0]["PlaylistItemId"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist item should include PlaylistItemId"))?
        .to_string();

    let move_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Playlists/{playlist_id}/Items/{moved_entry_id}/Move/1"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(move_response.status(), StatusCode::NO_CONTENT);

    let moved_items = get_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}/Items"),
        &owner_token,
    )
    .await?;
    assert_eq!(moved_items["Items"][1]["Id"], moved_item_id);

    let users = get_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}/Users"),
        &owner_token,
    )
    .await?;
    assert_eq!(users[0]["UserId"], share_user_id);
    assert_eq!(users[0]["CanEdit"], false);

    let unauth_malformed_share = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Playlists/{playlist_id}/Users/{share_user_id}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(unauth_malformed_share.status(), StatusCode::UNAUTHORIZED);

    let auth_malformed_share = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Playlists/{playlist_id}/Users/{share_user_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(auth_malformed_share.status(), StatusCode::BAD_REQUEST);

    let share = post_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}/Users/{share_user_id}"),
        &owner_token,
        json!({ "canEdit": true }),
    )
    .await?;
    assert_eq!(share.status(), StatusCode::NO_CONTENT);
    let users = get_json(
        router.clone(),
        &format!("/Playlists/{playlist_id}/Users"),
        &owner_token,
    )
    .await?;
    assert_eq!(users[0]["UserId"], share_user_id);
    assert_eq!(users[0]["CanEdit"], true);

    let remove_share = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Playlists/{playlist_id}/Users/{share_user_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remove_share.status(), StatusCode::NO_CONTENT);

    let first_entry_id = moved_items["Items"][0]["PlaylistItemId"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist item should include PlaylistItemId"))?;
    let second_entry_id = moved_items["Items"][1]["PlaylistItemId"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist item should include PlaylistItemId"))?;
    let remaining_item_id = moved_items["Items"][2]["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("playlist item should include Id"))?
        .to_string();
    let remove = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Playlists/{playlist_id}/Items?EntryIds={first_entry_id}&EntryIds={second_entry_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remove.status(), StatusCode::NO_CONTENT);

    let remaining = get_json(
        router,
        &format!("/Playlists/{playlist_id}/Items"),
        &owner_token,
    )
    .await?;
    assert_eq!(remaining["TotalRecordCount"], 1);
    assert_eq!(remaining["Items"][0]["Id"], remaining_item_id);

    Ok(())
}

async fn get_json(router: axum::Router, uri: &str, access_token: &str) -> Result<Value> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    response_json(response).await
}

async fn post_json(
    router: axum::Router,
    uri: &str,
    access_token: &str,
    body: Value,
) -> Result<axum::response::Response> {
    Ok(router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&body)?))?,
        )
        .await?)
}

async fn response_json(response: axum::response::Response) -> Result<Value> {
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    serde_json::from_slice(&body).map_err(anyhow::Error::from)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
