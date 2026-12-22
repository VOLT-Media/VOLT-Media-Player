use std::{future::Future, sync::Arc};

use anyhow::{Context, Result, anyhow};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::ids::{CollectionId, MovieId};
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
async fn collection_routes_should_create_add_and_remove_items() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        collection_routes_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL collection smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_collections_{}", uuid::Uuid::now_v7().simple());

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

async fn collection_routes_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app, "collection-compat")?;
    let actor = app.authenticate_access_token(&owner_token, false)?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    let first_item_id = MovieId::new().to_string();
    let second_item_id = MovieId::new().to_string();
    let third_item_id = MovieId::new().to_string();
    let fourth_item_id = MovieId::new().to_string();

    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Collections?Name=Favorites")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Collections?Name=Favorites&Ids={first_item_id}&Ids={second_item_id}&IsLocked=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(create.status(), StatusCode::OK);
    let create_json = response_json(create).await?;
    let collection_id = create_json["Id"]
        .as_str()
        .ok_or_else(|| anyhow!("collection create should return Id"))?
        .parse::<CollectionId>()?;

    let created = app
        .collection(&actor, collection_id)?
        .ok_or_else(|| anyhow!("created collection should be persisted"))?;
    assert_eq!(created.name, "Favorites");
    assert_eq!(created.is_locked, true);
    assert_eq!(
        created.item_ids,
        vec![first_item_id.clone(), second_item_id.clone()]
    );

    let add = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Collections/{collection_id}/Items?Ids={third_item_id}&Ids={fourth_item_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(add.status(), StatusCode::NO_CONTENT);
    let with_added = app
        .collection(&actor, collection_id)?
        .ok_or_else(|| anyhow!("collection should still exist after add"))?;
    assert_eq!(
        with_added.item_ids,
        vec![
            first_item_id.clone(),
            second_item_id.clone(),
            third_item_id.clone(),
            fourth_item_id.clone()
        ]
    );

    let remove = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/Collections/{collection_id}/Items?Ids={first_item_id}&Ids={third_item_id}"
                ))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remove.status(), StatusCode::NO_CONTENT);
    let remaining = app
        .collection(&actor, collection_id)?
        .ok_or_else(|| anyhow!("collection should still exist after remove"))?;
    assert_eq!(remaining.item_ids, vec![second_item_id, fourth_item_id]);

    Ok(())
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
