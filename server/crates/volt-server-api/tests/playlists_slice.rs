use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use serde::de::DeserializeOwned;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use volt_client_core::playlists::graphql::{
    ADD_PLAYLIST_ITEMS_MUTATION, CREATE_PLAYLIST_MUTATION, MOVE_PLAYLIST_ITEM_MUTATION,
    PLAYLIST_EVENT_HISTORY_QUERY, PLAYLIST_EVENTS_SUBSCRIPTION, PLAYLIST_QUERY, PLAYLISTS_QUERY,
    REMOVE_PLAYLIST_ITEMS_MUTATION, REMOVE_PLAYLIST_SHARE_MUTATION, UPDATE_PLAYLIST_MUTATION,
    UPDATE_PLAYLIST_SHARE_MUTATION,
};
use volt_model::library::MetadataEnrichmentState;
use volt_model::playlists::{
    PLAYLIST_CREATED_TOPIC, PLAYLIST_ITEMS_UPDATED_TOPIC, PLAYLIST_SHARING_UPDATED_TOPIC,
    PLAYLIST_UPDATED_TOPIC, PlaylistCreated, PlaylistItemSnapshot, PlaylistItemsUpdated,
    PlaylistSharingUpdated, PlaylistUpdated,
};
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{ResolvedExternalRef, ResolvedMovieMetadata};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn graphql_request(
    app: &Arc<App>,
    actor: ActorContext,
    query: impl Into<String>,
) -> GraphqlRequest {
    GraphqlRequest::new(query)
        .data(RequestActor { actor })
        .data(RequestAction {
            action: app.graphql_action_context(false),
        })
}

fn owner_actor(app: &Arc<App>) -> Result<ActorContext> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "playlists-graphql".to_string(),
            name: "Playlists GraphQL".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&auth.access_token, false)
}

fn library_base(config: &AppConfig) -> std::path::PathBuf {
    config
        .database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf()
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn create_media_file(root: &str, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let path = std::path::Path::new(root).join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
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

fn smg_movie_metadata(title: &str, release_year: Option<u16>) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: Some(format!("{title}, The")),
        summary: Some("An enriched movie summary.".to_string()),
        release_year,
        poster_url: Some("https://images.example.test/poster.jpg".to_string()),
        runtime_ms: Some(6_900_000),
        status: Some("released".to_string()),
        studio: Some("Paramount".to_string()),
        genres: Vec::new(),
        language: Some("eng".to_string()),
        external_refs: vec![
            ResolvedExternalRef {
                namespace: "tvdb".to_string(),
                value: "123".to_string(),
            },
            ResolvedExternalRef {
                namespace: "imdb".to_string(),
                value: "tt2543164".to_string(),
            },
        ],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("smg".to_string()),
        enriched_at_ms: 1_700_000_000_000,
    }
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

#[tokio::test]
async fn playlist_graphql_actions_emit_events_and_project_state() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        playlist_graphql_actions_emit_events_and_project_state_case(config, expected_engine).await
    })
    .await
}

#[tokio::test]
async fn playlist_items_resolve_playable_summaries() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        playlist_items_resolve_playable_summaries_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL playlists GraphQL smoke; VOLT_TEST_POSTGRES_URL is not set");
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

async fn playlist_items_resolve_playable_summaries_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let base = library_base(&config);
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = owner_actor(&app)?;

    let root_path = create_library_path(&base, "playlist-movies")?;
    create_media_file(&root_path, "Arrival (2016).mp4", b"movie bytes")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: Some("movies".to_string()),
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .context("candidate after playlist movie scan")?;
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    let movie = repository
        .resolve_movie_candidate(candidate.id, &smg_movie_metadata("Arrival", Some(2016)))?;
    let playable_ref = format!("movie:{}", movie.id);

    let create_response = schema
        .execute(
            graphql_request(&app, actor.clone(), CREATE_PLAYLIST_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "name": "Arrival Night",
                        "itemIds": [playable_ref.clone()]
                    }
                })),
            ),
        )
        .await;
    assert!(
        create_response.errors.is_empty(),
        "{:?}",
        create_response.errors
    );
    let create_json = create_response.data.into_json()?;
    let playlist_id = create_json["createPlaylist"]["id"]
        .as_str()
        .context("playlist id")?;

    let query_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYLIST_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "id": playlist_id
                })),
            ),
        )
        .await;
    assert!(
        query_response.errors.is_empty(),
        "{:?}",
        query_response.errors
    );
    let query_json = query_response.data.into_json()?;
    let playable = &query_json["playlist"]["items"][0]["playable"];
    assert_eq!(playable["playableRef"], playable_ref);
    assert_eq!(playable["itemKind"], "MOVIE");
    assert_eq!(playable["displayTitle"], "Arrival");
    assert_eq!(
        playable["primaryArtwork"]["url"],
        "https://images.example.test/poster.jpg"
    );
    assert_eq!(playable["primaryArtwork"]["source"], "REMOTE");
    Ok(())
}

async fn playlist_graphql_actions_emit_events_and_project_state_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let schema = build_schema(app.clone());
    let actor = owner_actor(&app)?;

    let mut stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let create_response = schema
        .execute(
            graphql_request(&app, actor.clone(), CREATE_PLAYLIST_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "name": "Movie Night",
                        "itemIds": ["movie:arrival", "movie:contact"]
                    }
                })),
            ),
        )
        .await;
    assert!(
        create_response.errors.is_empty(),
        "{:?}",
        create_response.errors
    );
    let create_json = create_response.data.into_json()?;
    let created = &create_json["createPlaylist"];
    let playlist_id = created["id"].as_str().context("playlist id")?;
    let owner_user_id = created["ownerUserId"].as_str().context("owner user id")?;
    assert_eq!(created["name"], "Movie Night");
    assert_eq!(created["openAccess"], false);
    assert_eq!(created["itemIds"][0], "movie:arrival");
    assert_eq!(created["items"][0]["position"], 0);
    assert!(created["createdAtMs"].as_u64().unwrap_or_default() > 0);

    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .context("playlist created event response")?;
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], PLAYLIST_CREATED_TOPIC);
    let event_payload: PlaylistCreated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.name, "Movie Night");
    assert_eq!(event_payload.items.len(), 2);
    let durable_event_payload =
        latest_playlist_event_payload::<PlaylistCreated>(&app, PLAYLIST_CREATED_TOPIC)?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(
        durable_event_payload.owner_user_id.to_string(),
        owner_user_id
    );
    assert_eq!(durable_event_payload.name, "Movie Night");
    assert_eq!(
        playlist_item_ids(&durable_event_payload.items),
        vec!["movie:arrival", "movie:contact"]
    );

    let query_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYLIST_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "id": playlist_id
                })),
            ),
        )
        .await;
    assert!(
        query_response.errors.is_empty(),
        "{:?}",
        query_response.errors
    );
    let query_json = query_response.data.into_json()?;
    assert_eq!(query_json["playlist"]["id"], playlist_id);
    assert_eq!(query_json["playlist"]["itemIds"][1], "movie:contact");

    let list_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYLISTS_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "ownerUserId": owner_user_id
                })),
            ),
        )
        .await;
    assert!(
        list_response.errors.is_empty(),
        "{:?}",
        list_response.errors
    );
    let list_json = list_response.data.into_json()?;
    assert_eq!(list_json["playlists"][0]["id"], playlist_id);

    let mut stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let update_next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut update_playlist_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYLIST_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playlistId": playlist_id
                }
            })),
        ),
    ));
    let update_playlist_next = tokio::spawn(async move { update_playlist_stream.next().await });
    tokio::task::yield_now().await;

    let update_response = schema
        .execute(
            graphql_request(&app, actor.clone(), UPDATE_PLAYLIST_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "name": "Movie Night: Director's Cut",
                        "openAccess": true
                    }
                })),
            ),
        )
        .await;
    assert!(
        update_response.errors.is_empty(),
        "{:?}",
        update_response.errors
    );
    let update_json = update_response.data.into_json()?;
    assert_eq!(
        update_json["updatePlaylist"]["name"],
        "Movie Night: Director's Cut"
    );
    assert_eq!(update_json["updatePlaylist"]["openAccess"], true);
    assert_eq!(update_json["updatePlaylist"]["itemIds"][1], "movie:contact");
    let update_playlist_event_response =
        tokio::time::timeout(Duration::from_secs(2), update_playlist_next)
            .await??
            .context("typed playlist updated event response")?;
    assert!(update_playlist_event_response.errors.is_empty());
    let update_playlist_event_json = update_playlist_event_response.data.into_json()?;
    let update_playlist_event = &update_playlist_event_json["playlistEvents"];
    assert_eq!(update_playlist_event["eventKind"], "UPDATED");
    assert_eq!(update_playlist_event["playlist"]["id"], playlist_id);
    assert_eq!(
        update_playlist_event["playlist"]["name"],
        "Movie Night: Director's Cut"
    );
    assert_eq!(update_playlist_event["playlist"]["openAccess"], true);
    let event_response = tokio::time::timeout(Duration::from_secs(2), update_next_response)
        .await??
        .context("playlist updated event response")?;
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], PLAYLIST_UPDATED_TOPIC);
    let event_payload: PlaylistUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(event_payload.name, "Movie Night: Director's Cut");
    assert!(event_payload.open_access);
    assert_eq!(
        playlist_item_ids(&event_payload.items),
        vec!["movie:arrival", "movie:contact"]
    );
    let durable_event_payload =
        latest_playlist_event_payload::<PlaylistUpdated>(&app, PLAYLIST_UPDATED_TOPIC)?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(durable_event_payload.name, "Movie Night: Director's Cut");
    assert!(durable_event_payload.open_access);
    assert_eq!(
        playlist_item_ids(&durable_event_payload.items),
        vec!["movie:arrival", "movie:contact"]
    );

    let mut stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut playlist_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYLIST_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playlistId": playlist_id
                }
            })),
        ),
    ));
    let playlist_next = tokio::spawn(async move { playlist_stream.next().await });
    tokio::task::yield_now().await;

    let add_response = schema
        .execute(
            graphql_request(&app, actor.clone(), ADD_PLAYLIST_ITEMS_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "itemIds": ["movie:solaris"],
                        "position": 1
                    }
                })),
            ),
        )
        .await;
    assert!(add_response.errors.is_empty(), "{:?}", add_response.errors);
    let add_json = add_response.data.into_json()?;
    assert_eq!(add_json["addPlaylistItems"]["itemIds"][1], "movie:solaris");
    let remove_entry_id = add_json["addPlaylistItems"]["items"][0]["id"]
        .as_str()
        .context("playlist item id")?;
    let playlist_event_response = tokio::time::timeout(Duration::from_secs(2), playlist_next)
        .await??
        .context("typed playlist items updated event response")?;
    assert!(playlist_event_response.errors.is_empty());
    let playlist_event_json = playlist_event_response.data.into_json()?;
    let playlist_event = &playlist_event_json["playlistEvents"];
    assert!(playlist_event["sequence"].as_u64().unwrap_or_default() > 0);
    assert!(playlist_event["occurredAtMs"].as_u64().unwrap_or_default() > 0);
    assert_eq!(playlist_event["eventKind"], "ITEMS_UPDATED");
    assert_eq!(playlist_event["playlist"]["id"], playlist_id);
    assert_eq!(playlist_event["playlist"]["itemIds"][1], "movie:solaris");
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .context("playlist items updated event response")?;
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], PLAYLIST_ITEMS_UPDATED_TOPIC);
    let event_payload: PlaylistItemsUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.items.len(), 3);
    let durable_event_payload =
        latest_playlist_event_payload::<PlaylistItemsUpdated>(&app, PLAYLIST_ITEMS_UPDATED_TOPIC)?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(
        durable_event_payload.owner_user_id.to_string(),
        owner_user_id
    );
    assert_eq!(
        playlist_item_ids(&durable_event_payload.items),
        vec!["movie:arrival", "movie:solaris", "movie:contact"]
    );

    let history_response = schema
        .execute(
            graphql_request(&app, actor.clone(), PLAYLIST_EVENT_HISTORY_QUERY).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "afterSequence": 0,
                        "limit": 10,
                        "filter": {
                            "playlistId": playlist_id
                        }
                    }
                })),
            ),
        )
        .await;
    assert!(
        history_response.errors.is_empty(),
        "{:?}",
        history_response.errors
    );
    let history_json = history_response.data.into_json()?;
    let history_events = history_json["playlistEventHistory"]
        .as_array()
        .context("playlist event history")?;
    assert_eq!(history_events.len(), 3);
    assert_eq!(history_events[0]["eventKind"], "CREATED");
    assert_eq!(history_events[0]["playlist"]["id"], playlist_id);
    assert_eq!(history_events[1]["eventKind"], "UPDATED");
    assert_eq!(
        history_events[1]["playlist"]["name"],
        "Movie Night: Director's Cut"
    );
    assert_eq!(history_events[1]["playlist"]["openAccess"], true);
    assert_eq!(history_events[2]["eventKind"], "ITEMS_UPDATED");
    assert_eq!(history_events[2]["playlist"]["itemIds"][1], "movie:solaris");

    let mut move_playlist_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYLIST_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playlistId": playlist_id
                }
            })),
        ),
    ));
    let move_playlist_next = tokio::spawn(async move { move_playlist_stream.next().await });
    tokio::task::yield_now().await;

    let move_response = schema
        .execute(
            graphql_request(&app, actor.clone(), MOVE_PLAYLIST_ITEM_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "playlistItemId": remove_entry_id,
                        "newIndex": 2
                    }
                })),
            ),
        )
        .await;
    assert!(
        move_response.errors.is_empty(),
        "{:?}",
        move_response.errors
    );
    let move_json = move_response.data.into_json()?;
    assert_eq!(
        move_json["movePlaylistItem"]["itemIds"]
            .as_array()
            .expect("moved item ids")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["movie:solaris", "movie:contact", "movie:arrival"]
    );
    let move_event_response = tokio::time::timeout(Duration::from_secs(2), move_playlist_next)
        .await??
        .context("typed playlist item moved event response")?;
    assert!(move_event_response.errors.is_empty());
    let move_event_json = move_event_response.data.into_json()?;
    let move_event = &move_event_json["playlistEvents"];
    assert_eq!(move_event["eventKind"], "ITEMS_UPDATED");
    assert_eq!(move_event["playlist"]["id"], playlist_id);
    assert_eq!(
        move_event["playlist"]["itemIds"]
            .as_array()
            .expect("moved event item ids")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["movie:solaris", "movie:contact", "movie:arrival"]
    );
    let durable_event_payload =
        latest_playlist_event_payload::<PlaylistItemsUpdated>(&app, PLAYLIST_ITEMS_UPDATED_TOPIC)?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(
        playlist_item_ids(&durable_event_payload.items),
        vec!["movie:solaris", "movie:contact", "movie:arrival"]
    );

    let mut stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let share_user_id = volt_model::identity::ids::UserId::new().to_string();
    let share_response = schema
        .execute(
            graphql_request(&app, actor.clone(), UPDATE_PLAYLIST_SHARE_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "userId": share_user_id,
                        "canEdit": true
                    }
                })),
            ),
        )
        .await;
    assert!(
        share_response.errors.is_empty(),
        "{:?}",
        share_response.errors
    );
    let share_json = share_response.data.into_json()?;
    assert_eq!(
        share_json["updatePlaylistShare"]["shares"][0]["userId"],
        share_user_id
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .context("playlist sharing updated event response")?;
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(
        event_json["events"]["topic"],
        PLAYLIST_SHARING_UPDATED_TOPIC
    );
    let event_payload: PlaylistSharingUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(event_payload.shares.len(), 1);
    let durable_event_payload = latest_playlist_event_payload::<PlaylistSharingUpdated>(
        &app,
        PLAYLIST_SHARING_UPDATED_TOPIC,
    )?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(
        durable_event_payload.owner_user_id.to_string(),
        owner_user_id
    );
    assert_eq!(durable_event_payload.shares.len(), 1);
    assert_eq!(
        durable_event_payload.shares[0].user_id.to_string(),
        share_user_id
    );
    assert!(durable_event_payload.shares[0].can_edit);

    let mut remove_share_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYLIST_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playlistId": playlist_id
                }
            })),
        ),
    ));
    let remove_share_next = tokio::spawn(async move { remove_share_stream.next().await });
    tokio::task::yield_now().await;

    let remove_share_response = schema
        .execute(
            graphql_request(&app, actor.clone(), REMOVE_PLAYLIST_SHARE_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "userId": share_user_id
                    }
                })),
            ),
        )
        .await;
    assert!(
        remove_share_response.errors.is_empty(),
        "{:?}",
        remove_share_response.errors
    );
    let remove_share_json = remove_share_response.data.into_json()?;
    assert!(
        remove_share_json["removePlaylistShare"]["shares"]
            .as_array()
            .context("removed playlist shares")?
            .is_empty()
    );
    let remove_share_event_response =
        tokio::time::timeout(Duration::from_secs(2), remove_share_next)
            .await??
            .context("typed playlist share removed event response")?;
    assert!(remove_share_event_response.errors.is_empty());
    let remove_share_event_json = remove_share_event_response.data.into_json()?;
    let remove_share_event = &remove_share_event_json["playlistEvents"];
    assert_eq!(remove_share_event["eventKind"], "SHARING_UPDATED");
    assert_eq!(remove_share_event["playlist"]["id"], playlist_id);
    assert!(
        remove_share_event["playlist"]["shares"]
            .as_array()
            .context("removed playlist share event shares")?
            .is_empty()
    );
    let durable_event_payload = latest_playlist_event_payload::<PlaylistSharingUpdated>(
        &app,
        PLAYLIST_SHARING_UPDATED_TOPIC,
    )?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert!(durable_event_payload.shares.is_empty());

    let mut stream = Box::pin(schema.clone().execute_stream(graphql_request(
        &app,
        actor.clone(),
        r#"
        subscription {
          events {
            topic
            payloadJson
          }
        }
        "#,
    )));
    let next_response = tokio::spawn(async move { stream.next().await });
    tokio::task::yield_now().await;

    let mut remove_item_stream = Box::pin(schema.clone().execute_stream(
        graphql_request(&app, actor.clone(), PLAYLIST_EVENTS_SUBSCRIPTION).variables(
            async_graphql::Variables::from_json(serde_json::json!({
                "filter": {
                    "playlistId": playlist_id
                }
            })),
        ),
    ));
    let remove_item_next = tokio::spawn(async move { remove_item_stream.next().await });
    tokio::task::yield_now().await;

    let remove_response = schema
        .execute(
            graphql_request(&app, actor, REMOVE_PLAYLIST_ITEMS_MUTATION).variables(
                async_graphql::Variables::from_json(serde_json::json!({
                    "input": {
                        "playlistId": playlist_id,
                        "entryIds": [remove_entry_id]
                    }
                })),
            ),
        )
        .await;
    assert!(
        remove_response.errors.is_empty(),
        "{:?}",
        remove_response.errors
    );
    let remove_json = remove_response.data.into_json()?;
    assert_eq!(
        remove_json["removePlaylistItems"]["itemIds"]
            .as_array()
            .expect("item ids")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["movie:solaris", "movie:contact"]
    );
    let remove_item_event_response = tokio::time::timeout(Duration::from_secs(2), remove_item_next)
        .await??
        .context("typed playlist item removed event response")?;
    assert!(remove_item_event_response.errors.is_empty());
    let remove_item_event_json = remove_item_event_response.data.into_json()?;
    let remove_item_event = &remove_item_event_json["playlistEvents"];
    assert_eq!(remove_item_event["eventKind"], "ITEMS_UPDATED");
    assert_eq!(remove_item_event["playlist"]["id"], playlist_id);
    assert_eq!(
        remove_item_event["playlist"]["itemIds"]
            .as_array()
            .expect("removed item event item ids")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["movie:solaris", "movie:contact"]
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), next_response)
        .await??
        .context("playlist item removed event response")?;
    assert!(event_response.errors.is_empty());
    let event_json = event_response.data.into_json()?;
    assert_eq!(event_json["events"]["topic"], PLAYLIST_ITEMS_UPDATED_TOPIC);
    let event_payload: PlaylistItemsUpdated = serde_json::from_str(
        event_json["events"]["payloadJson"]
            .as_str()
            .unwrap_or_default(),
    )?;
    assert_eq!(
        playlist_item_ids(&event_payload.items),
        vec!["movie:solaris", "movie:contact"]
    );
    let durable_event_payload =
        latest_playlist_event_payload::<PlaylistItemsUpdated>(&app, PLAYLIST_ITEMS_UPDATED_TOPIC)?;
    assert_eq!(durable_event_payload.playlist_id.to_string(), playlist_id);
    assert_eq!(
        playlist_item_ids(&durable_event_payload.items),
        vec!["movie:solaris", "movie:contact"]
    );
    Ok(())
}

fn latest_playlist_event_payload<T>(app: &App, topic: &str) -> Result<T>
where
    T: DeserializeOwned,
{
    let event_log_entry = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 100)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == topic)
        .with_context(|| format!("playlist event log entry for {topic}"))?;

    Ok(serde_json::from_value(event_log_entry.payload)?)
}

fn playlist_item_ids(items: &[PlaylistItemSnapshot]) -> Vec<&str> {
    items.iter().map(|item| item.item_id.as_str()).collect()
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
