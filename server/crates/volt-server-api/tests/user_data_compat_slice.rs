#[path = "support/listen.rs"]
mod listen;
use listen::listen;

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use std::{future::Future, sync::Arc, time::Duration};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::personalization::graphql::USER_ITEM_DATA_EVENT_HISTORY_QUERY;
use volt_model::personalization::USER_ITEM_DATA_UPDATED_TOPIC;
use volt_model::playback::PLAYBACK_BOOKMARK_UPDATED_TOPIC;
use volt_server_api::context::RequestActor;
use volt_server_api::{build_router, build_schema};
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
        chapters: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn user_data_compat_routes_should_read_and_update_item_state() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        user_data_compat_routes_case(config, "user-data-compat", expected_engine).await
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
        eprintln!("skipping PostgreSQL user data compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_user_data_compat_{}",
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

async fn user_data_compat_routes_case(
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
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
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
    for candidate in app.library_ingest_candidates(&actor, Some(root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let root_id = root.id.to_string();
    let schema = build_schema(app.clone());
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4603,
    ))));

    let items_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items?UserId={user_id}&ParentId={root_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(items_response.status(), StatusCode::OK);
    let items_body = to_bytes(items_response.into_body(), 64 * 1024).await?;
    let items: Value = serde_json::from_slice(&items_body)?;
    let movie_id = items["Items"][0]["Id"]
        .as_str()
        .expect("movie id")
        .to_string();

    let unauth_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserItems/{movie_id}/UserData"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_response.status(), StatusCode::UNAUTHORIZED);

    let user_data_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserItems/{movie_id}/UserData?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(user_data_response.status(), StatusCode::OK);
    let user_data_body = to_bytes(user_data_response.into_body(), 64 * 1024).await?;
    let user_data: Value = serde_json::from_slice(&user_data_body)?;
    assert_eq!(user_data["ItemId"].as_str(), Some(movie_id.as_str()));
    assert_eq!(user_data["IsFavorite"], false);
    assert_eq!(user_data["Played"], false);
    assert_eq!(user_data["PlayCount"], 0);
    assert_eq!(user_data["PlaybackPositionTicks"], 0);
    let item_ref = user_data["Key"].as_str().expect("item ref").to_string();
    assert!(
        item_ref.starts_with("movie:"),
        "expected movie item ref, got {item_ref}"
    );

    let mut user_item_data_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(format!(
                r#"
                subscription {{
                  userItemDataEvents(itemRef: "{item_ref}") {{
                    sequence
                    occurredAtMs
                    itemData {{
                      itemRef
                      isFavorite
                      played
                      playCount
                      personalRating
                    }}
                  }}
                }}
                "#
            ))
            .data(RequestActor {
                actor: actor.clone(),
            }),
        ),
    );
    let user_item_data_next_response =
        listen(async move { user_item_data_stream.next().await }).await;

    let favorite_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/UserFavoriteItems/{movie_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(favorite_response.status(), StatusCode::OK);
    let favorite_body = to_bytes(favorite_response.into_body(), 64 * 1024).await?;
    let favorite: Value = serde_json::from_slice(&favorite_body)?;
    assert_eq!(favorite["IsFavorite"], true);
    let event_response = tokio::time::timeout(Duration::from_secs(2), user_item_data_next_response)
        .await??
        .context("typed user item data event response")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["userItemDataEvents"];
    assert!(event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    let event_sequence = event["sequence"].clone();
    let event_item_data = &event["itemData"];
    assert_eq!(event_item_data["itemRef"], item_ref);
    assert_eq!(event_item_data["isFavorite"], true);
    assert_eq!(event_item_data["played"], false);

    let history_response = schema
        .execute(
            GraphqlRequest::new(USER_ITEM_DATA_EVENT_HISTORY_QUERY)
                .variables(async_graphql::Variables::from_json(json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 10,
                        "filter": {
                            "itemRef": item_ref.clone()
                        }
                    }
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        )
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_events = history_json["userItemDataEventHistory"]
        .as_array()
        .context("user item data event history")?;
    let history_event = history_events
        .iter()
        .find(|event| event["sequence"] == event_sequence)
        .context("replayed user item data event")?;
    assert_eq!(history_event["itemData"]["itemRef"], item_ref);
    assert_eq!(history_event["itemData"]["isFavorite"], true);

    let legacy_favorite_get = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Users/{user_id}/Items/{movie_id}/UserData"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(legacy_favorite_get.status(), StatusCode::OK);
    let legacy_favorite_body = to_bytes(legacy_favorite_get.into_body(), 64 * 1024).await?;
    let legacy_favorite: Value = serde_json::from_slice(&legacy_favorite_body)?;
    assert_eq!(legacy_favorite["IsFavorite"], true);

    let unfavorite_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}/FavoriteItems/{movie_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unfavorite_response.status(), StatusCode::OK);
    let unfavorite_body = to_bytes(unfavorite_response.into_body(), 64 * 1024).await?;
    let unfavorite: Value = serde_json::from_slice(&unfavorite_body)?;
    assert_eq!(unfavorite["IsFavorite"], false);

    let liked_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/UserItems/{movie_id}/Rating?UserId={user_id}&Likes=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(liked_response.status(), StatusCode::OK);
    let liked_body = to_bytes(liked_response.into_body(), 64 * 1024).await?;
    let liked: Value = serde_json::from_slice(&liked_body)?;
    assert_eq!(liked["Rating"], 1.0);
    assert_eq!(liked["Likes"], true);

    let disliked_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Users/{user_id}/Items/{movie_id}/Rating?Likes=false"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(disliked_response.status(), StatusCode::OK);
    let disliked_body = to_bytes(disliked_response.into_body(), 64 * 1024).await?;
    let disliked: Value = serde_json::from_slice(&disliked_body)?;
    assert_eq!(disliked["Rating"], 0.0);
    assert_eq!(disliked["Likes"], false);

    let delete_rating_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}/Items/{movie_id}/Rating"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_rating_response.status(), StatusCode::OK);
    let delete_rating_body = to_bytes(delete_rating_response.into_body(), 64 * 1024).await?;
    let delete_rating: Value = serde_json::from_slice(&delete_rating_body)?;
    assert!(delete_rating["Rating"].is_null());
    assert!(delete_rating["Likes"].is_null());

    let played_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/UserPlayedItems/{movie_id}?UserId={user_id}&DatePlayed=2024-01-02T03:04:05.678Z"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(played_response.status(), StatusCode::OK);
    let played_body = to_bytes(played_response.into_body(), 64 * 1024).await?;
    let played: Value = serde_json::from_slice(&played_body)?;
    assert_eq!(played["Played"], true);
    assert_eq!(played["PlayCount"], 1);
    assert_eq!(
        played["LastPlayedDate"].as_str(),
        Some("2024-01-02T03:04:05.678Z")
    );

    let unplayed_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Users/{user_id}/PlayedItems/{movie_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unplayed_response.status(), StatusCode::OK);
    let unplayed_body = to_bytes(unplayed_response.into_body(), 64 * 1024).await?;
    let unplayed: Value = serde_json::from_slice(&unplayed_body)?;
    assert_eq!(unplayed["Played"], false);
    assert_eq!(unplayed["PlayCount"], 0);

    let update_body = serde_json::to_vec(&json!({
        "IsFavorite": true,
        "Played": true,
        "PlaybackPositionTicks": 600_000_000_u64
    }))?;
    let update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Users/{user_id}/Items/{movie_id}/UserData"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(update_body))?,
        )
        .await?;
    assert_eq!(update_response.status(), StatusCode::OK);
    let update_body = to_bytes(update_response.into_body(), 64 * 1024).await?;
    let update: Value = serde_json::from_slice(&update_body)?;
    assert_eq!(update["IsFavorite"], true);
    assert_eq!(update["Played"], true);
    assert_eq!(update["PlaybackPositionTicks"], 600_000_000_u64);

    let position_get_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserItems/{movie_id}/UserData?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(position_get_response.status(), StatusCode::OK);
    let position_get_body = to_bytes(position_get_response.into_body(), 64 * 1024).await?;
    let position_get: Value = serde_json::from_slice(&position_get_body)?;
    assert_eq!(position_get["PlaybackPositionTicks"], 600_000_000_u64);

    // Marking it unwatched starts it over, and it is nothing to continue.
    let start_over = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/UserPlayedItems/{movie_id}?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let start_over: Value =
        serde_json::from_slice(&to_bytes(start_over.into_body(), 64 * 1024).await?)?;
    assert_eq!(start_over["PlaybackPositionTicks"], 0);

    let clear_position_body = serde_json::to_vec(&json!({
        "PlaybackPositionTicks": 0_u64
    }))?;
    let clear_position_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/UserItems/{movie_id}/UserData?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(clear_position_body))?,
        )
        .await?;
    assert_eq!(clear_position_response.status(), StatusCode::OK);
    let clear_position_body = to_bytes(clear_position_response.into_body(), 64 * 1024).await?;
    let clear_position: Value = serde_json::from_slice(&clear_position_body)?;
    assert_eq!(clear_position["PlaybackPositionTicks"], 0);
    let event_topics = app.datastore().event_log_store().list_topics().await?;
    assert!(
        event_topics
            .iter()
            .any(|topic| topic.as_str() == USER_ITEM_DATA_UPDATED_TOPIC)
    );
    assert!(
        event_topics
            .iter()
            .any(|topic| topic.as_str() == PLAYBACK_BOOKMARK_UPDATED_TOPIC)
    );

    let bad_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/UserItems/not-a-uuid/UserData?UserId={user_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_response.status(), StatusCode::BAD_REQUEST);

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
