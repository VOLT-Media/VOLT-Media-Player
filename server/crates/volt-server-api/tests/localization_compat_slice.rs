use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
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

fn viewer_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", client_device_id)
}

async fn get_json(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn localization_options_should_allow_first_time_setup_without_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        localization_options_should_allow_first_time_setup_without_authentication_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn localization_options_should_allow_first_time_setup_without_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, body) = get_json(router, "/Localization/Options", None).await?;

    assert_eq!(status, StatusCode::OK);
    assert!(
        body.as_array()
            .is_some_and(|options| options.iter().any(|option| option["Value"] == "en-US"))
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn localization_routes_should_require_authentication_after_setup() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        localization_routes_should_require_authentication_after_setup_case(config, expected_engine)
            .await
    })
    .await
}

async fn localization_routes_should_require_authentication_after_setup_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = router(app);

    let (status, _body) = get_json(router, "/Localization/Countries", None).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn localization_routes_should_return_jellyfin_shaped_read_models() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        localization_routes_should_return_jellyfin_shaped_read_models_case(config, expected_engine)
            .await
    })
    .await
}

async fn localization_routes_should_return_jellyfin_shaped_read_models_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let token = viewer_access_token(&app, "localization-compat-viewer")?;
    let router = router(app);

    let (culture_status, cultures) =
        get_json(router.clone(), "/Localization/Cultures", Some(&token)).await?;
    assert_eq!(culture_status, StatusCode::OK);
    assert_eq!(cultures.as_array().map(Vec::len), Some(494));
    let first_culture = &cultures[0];
    assert_eq!(first_culture["Name"], "Abkhazian");
    assert_eq!(first_culture["DisplayName"], "Abkhazian");
    assert_eq!(first_culture["TwoLetterISOLanguageName"], "ab");
    assert_eq!(first_culture["ThreeLetterISOLanguageName"], "abk");
    assert_eq!(first_culture["ThreeLetterISOLanguageNames"][0], "abk");
    assert!(cultures.as_array().is_some_and(|cultures| {
        cultures
            .windows(2)
            .all(|pair| pair[0]["DisplayName"].as_str() <= pair[1]["DisplayName"].as_str())
    }));
    let english = cultures
        .as_array()
        .and_then(|cultures| cultures.iter().find(|culture| culture["Name"] == "English"))
        .context("English culture row should be present")?;
    assert_eq!(english["TwoLetterISOLanguageName"], "en");
    assert_eq!(english["ThreeLetterISOLanguageName"], "eng");
    assert_eq!(english["ThreeLetterISOLanguageNames"][0], "eng");
    let french_canada = cultures
        .as_array()
        .and_then(|cultures| cultures.iter().find(|culture| culture["Name"] == "fr-ca"))
        .context("French (Canada) culture row should be present")?;
    assert_eq!(french_canada["DisplayName"], "French (Canada)");
    assert_eq!(french_canada["TwoLetterISOLanguageName"], "fr-ca");

    let (country_status, countries) =
        get_json(router.clone(), "/Localization/Countries", Some(&token)).await?;
    assert_eq!(country_status, StatusCode::OK);
    assert_eq!(countries.as_array().map(Vec::len), Some(140));
    let first_country = &countries[0];
    assert_eq!(first_country["Name"], "AF");
    assert_eq!(first_country["DisplayName"], "Afghanistan");
    assert_eq!(first_country["TwoLetterISORegionName"], "AF");
    assert_eq!(first_country["ThreeLetterISORegionName"], "AFG");
    let united_states = countries
        .as_array()
        .and_then(|countries| countries.iter().find(|country| country["Name"] == "US"))
        .context("United States country row should be present")?;
    assert_eq!(united_states["DisplayName"], "United States");
    assert_eq!(united_states["ThreeLetterISORegionName"], "USA");

    let (options_status, options) =
        get_json(router.clone(), "/Localization/Options", Some(&token)).await?;
    assert_eq!(options_status, StatusCode::OK);
    assert_eq!(options.as_array().map(Vec::len), Some(104));
    assert!(options.as_array().is_some_and(|options| {
        options.windows(2).all(|pair| {
            pair[0]["Name"].as_str().unwrap_or_default().to_lowercase()
                <= pair[1]["Name"].as_str().unwrap_or_default().to_lowercase()
        })
    }));
    assert!(options.as_array().is_some_and(|options| {
        options
            .iter()
            .any(|option| option["Name"] == "English" && option["Value"] == "en-US")
    }));
    assert!(
        options
            .as_array()
            .is_some_and(|options| options.iter().any(|option| option["Value"] == "es_419"))
    );
    assert!(options.as_array().is_some_and(|options| {
        options
            .iter()
            .any(|option| option["Name"] == "pr" && option["Value"] == "pr")
    }));

    let (rating_status, ratings) =
        get_json(router, "/Localization/ParentalRatings", Some(&token)).await?;
    assert_eq!(rating_status, StatusCode::OK);
    assert_eq!(ratings.as_array().map(Vec::len), Some(56));
    let first_rating = &ratings[0];
    assert_eq!(first_rating["Name"], "Unrated");
    assert_eq!(first_rating["Value"], Value::Null);
    assert_eq!(first_rating["RatingScore"], Value::Null);
    assert!(
        ratings
            .as_array()
            .is_some_and(
                |ratings| ratings.iter().any(|rating| rating["Name"] == "TV-MA"
                    && rating["Value"] == 17
                    && rating["RatingScore"]["score"] == 17
                    && rating["RatingScore"]["subScore"] == 1)
            )
    );

    Ok(())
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
        eprintln!("skipping PostgreSQL localization smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_localization_{}", uuid::Uuid::now_v7().simple());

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

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
