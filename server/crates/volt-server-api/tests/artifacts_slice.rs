#[path = "support/listen.rs"]
mod listen;
use listen::listen;

mod support;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request as HttpRequest, StatusCode};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_client_core::artifacts::graphql::{
    ARTIFACT_EVENT_HISTORY_QUERY, ARTIFACT_EVENTS_SUBSCRIPTION, DELETE_SUBTITLE_ARTIFACT_MUTATION,
    DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION, DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
    LOAD_SEEK_ARTIFACT_COUNTS_QUERY, LOAD_SEEK_ARTIFACT_QUERY, LOAD_SUBTITLES_QUERY,
    LOAD_TRICKPLAY_TILES_QUERY,
};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{MediaSourceId, MovieId};
use volt_model::library::{
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC, LibrarySeekArtifactsDerived,
    LibrarySubtitleArtifactsDerived,
};
use volt_server_api::context::RequestActor;
use volt_server_api::{build_router, build_schema};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.subtitle_artifacts_dir = root.join("artifacts").join("subtitles");
    config.trickplay_artifacts_dir = root.join("artifacts").join("trickplay");
    config
}

async fn execute_client_core_operation(
    schema: &volt_server_api::VoltSchema,
    actor: &ActorContext,
    operation: &str,
    variables: serde_json::Value,
) -> Result<serde_json::Value> {
    let response = schema
        .execute(
            GraphqlRequest::new(operation)
                .variables(async_graphql::Variables::from_json(variables))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        )
        .await;
    if !response.errors.is_empty() {
        anyhow::bail!(
            "client-core artifact operation failed: {:?}",
            response.errors
        );
    }
    Ok(response.data.into_json()?)
}

/// One runtime for all direct database work. A pooled PostgreSQL connection stops answering once
/// the runtime that opened it is gone, so a runtime per call would break the next test step.
fn sql_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("test database runtime")
    });
    &RUNTIME
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-api-artifacts-sql".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("artifact datastore thread panicked"))?;
    }

    sql_runtime().block_on(future)
}

fn authenticated_actor_and_token(app: &App) -> Result<(ActorContext, String)> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "volt-artifacts-api-tests".to_string(),
            name: "Volt Artifact API Tests".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&auth.access_token, false)?;
    Ok((actor, auth.access_token))
}

fn seed_ready_subtitle_artifact(
    app: &App,
    root: &std::path::Path,
) -> Result<(MovieId, MediaSourceId)> {
    let library_path = root.join("library");
    std::fs::create_dir_all(&library_path)?;
    let source_path = library_path.join("Arrival (2016).mkv");
    std::fs::write(&source_path, b"movie bytes")?;
    let library_root = app.add_library_root(
        &app.system_actor(),
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;

    let movie_id = MovieId::new();
    let media_source_id = MediaSourceId::new();
    let now_ms = TimestampMs::now().0;
    let artifact_dir = root
        .join("artifacts")
        .join("subtitles")
        .join(media_source_id.to_string());
    std::fs::create_dir_all(&artifact_dir)?;
    let artifact_path = artifact_dir.join("2.vtt");
    std::fs::write(
        &artifact_path,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n",
    )?;
    let trickplay_dir = root
        .join("artifacts")
        .join("trickplay")
        .join(media_source_id.to_string())
        .join("320");
    std::fs::create_dir_all(&trickplay_dir)?;
    let trickplay_tile_path = trickplay_dir.join("0.jpg");
    std::fs::write(&trickplay_tile_path, fake_trickplay_tile_bytes())?;

    let movie_id_text = movie_id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let library_root_id_text = library_root.id.to_string();
    let source_path_text = source_path.display().to_string();
    let artifact_path_text = artifact_path.display().to_string();
    let trickplay_dir_text = trickplay_dir.display().to_string();
    let source_size = i64::try_from(std::fs::metadata(&source_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_for_source = movie_id_text.clone();
        let library_root_id_for_source = library_root_id_text.clone();
        let media_source_id_for_artifact = media_source_id_text.clone();
        let source_path_for_artifact = source_path_text.clone();
        let media_source_id_for_trickplay = media_source_id_text.clone();
        let media_source_id_for_seek = media_source_id_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Arrival', 'First contact.', 2016, 1, ?3, ?3)",
            )
            .bind(movie_id_text)
            .bind(library_root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    ?1, ?2, 'movie', ?3, ?4, 'Arrival (2016).mkv', 'Arrival (2016).mkv', ?5, ?6,
                    'test', 'sig-arrival', 'sig-arrival', 'available', 'ready', null, null, null,
                    'matroska', 'h264', null, null, null, null, null, null, null, null, '[]', '[]',
                    ?7, ?7, ?7, null
                )
                ",
            )
            .bind(media_source_id_text)
            .bind(library_root_id_for_source)
            .bind(movie_id_for_source)
            .bind(source_path_text)
            .bind(source_size)
            .bind(now_ms)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    ?1, 2, 'sig-arrival', ?2, 'subrip', 'eng', 'English', 1, 0, 0, 'embedded_text',
                    'ready', 'vtt', ?3, null, ?4, null
                )
                ",
            )
            .bind(media_source_id_for_artifact)
            .bind(source_path_for_artifact)
            .bind(artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into trickplay_artifacts (
                    media_source_id, width, source_revision, status, height, tile_width,
                    tile_height, interval_ms, thumbnail_count, tile_count, output_dir,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    ?1, 320, 'sig-arrival', 'ready', 180, 10, 10, 10000, 1, 1,
                    ?2, null, ?3, null
                )
                ",
            )
            .bind(media_source_id_for_trickplay)
            .bind(trickplay_dir_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into seek_artifacts (
                    media_source_id, source_revision, container, status, seek_points_ms_json,
                    first_keyframe_ms, last_keyframe_ms, max_keyframe_gap_ms, failure_summary,
                    updated_at_ms, failed_at_ms
                ) values (
                    ?1, 'sig-arrival', 'matroska', 'ready', '[0,10000,20000]',
                    0, 20000, 10000, null, ?2, null
                )
                ",
            )
            .bind(media_source_id_for_seek)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Arrival', 'First contact.', 2016, true, $3, $3)",
            )
            .bind(&movie_id_text)
            .bind(&library_root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    $1, $2, 'movie', $3, $4, 'Arrival (2016).mkv', 'Arrival (2016).mkv', $5, $6,
                    'test', 'sig-arrival', 'sig-arrival', 'available', 'ready', null, null, null,
                    'matroska', 'h264', null, null, null, null, null, null, null, null, '[]', '[]',
                    $7, $7, $7, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(&library_root_id_text)
            .bind(&movie_id_text)
            .bind(&source_path_text)
            .bind(source_size)
            .bind(now_ms)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    $1, 2, 'sig-arrival', $2, 'subrip', 'eng', 'English', true, false, false, 'embedded_text',
                    'ready', 'vtt', $3, null, $4, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(&source_path_text)
            .bind(&artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into trickplay_artifacts (
                    media_source_id, width, source_revision, status, height, tile_width,
                    tile_height, interval_ms, thumbnail_count, tile_count, output_dir,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    $1, 320, 'sig-arrival', 'ready', 180, 10, 10, 10000, 1, 1,
                    $2, null, $3, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(&trickplay_dir_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "
                insert into seek_artifacts (
                    media_source_id, source_revision, container, status, seek_points_ms_json,
                    first_keyframe_ms, last_keyframe_ms, max_keyframe_gap_ms, failure_summary,
                    updated_at_ms, failed_at_ms
                ) values (
                    $1, 'sig-arrival', 'matroska', 'ready', '[0,10000,20000]',
                    0, 20000, 10000, null, $2, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok((movie_id, media_source_id))
}

fn seed_ready_external_subtitle_artifact(
    app: &App,
    root: &std::path::Path,
) -> Result<(MovieId, MediaSourceId)> {
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(app, root)?;
    let now_ms = i64::try_from(TimestampMs::now().0)?;
    let source_dir = root
        .join("artifacts")
        .join("subtitles")
        .join(media_source_id.to_string());
    std::fs::create_dir_all(&source_dir)?;
    let source_path = source_dir.join("external-5.srt");
    let artifact_path = source_dir.join("external-5.vtt");
    std::fs::write(&source_path, "1\n00:00:01,000 --> 00:00:02,000\nHola\n")?;
    std::fs::write(
        &artifact_path,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHola\n",
    )?;

    let media_source_id_text = media_source_id.to_string();
    let source_path_text = source_path.display().to_string();
    let artifact_path_text = artifact_path.display().to_string();

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    ?1, 5, 'sig-arrival', ?2, 'subrip', 'spa', 'Spanish', 0, 0, 0, 'external_text',
                    'ready', 'vtt', ?3, null, ?4, null
                )
                ",
            )
            .bind(media_source_id_text)
            .bind(source_path_text)
            .bind(artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                insert into subtitle_artifacts (
                    media_source_id, stream_index, source_revision, subtitle_source_path, codec, language,
                    title, is_default, is_forced, is_sdh, delivery_kind, status, format, artifact_path,
                    failure_summary, updated_at_ms, failed_at_ms
                ) values (
                    $1, 5, 'sig-arrival', $2, 'subrip', 'spa', 'Spanish', false, false, false, 'external_text',
                    'ready', 'vtt', $3, null, $4, null
                )
                ",
            )
            .bind(&media_source_id_text)
            .bind(&source_path_text)
            .bind(&artifact_path_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok((movie_id, media_source_id))
}

#[tokio::test(flavor = "multi_thread")]
async fn subtitles_query_and_http_route_expose_ready_webvtt_artifacts() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        subtitles_query_and_http_route_expose_ready_webvtt_artifacts_case(
            config,
            &root,
            expected_engine,
        )
        .await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_subtitle_artifact_graphql_emits_event_and_updates_projection() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        delete_subtitle_artifact_graphql_case(config, &root, expected_engine).await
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
        eprintln!(
            "skipping PostgreSQL subtitle artifacts smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_api_subtitle_artifacts_{}",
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

async fn subtitles_query_and_http_route_expose_ready_webvtt_artifacts_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (actor, access_token) = authenticated_actor_and_token(&app)?;
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(&app, root)?;
    let schema = build_schema(app.clone());

    let json = execute_client_core_operation(
        &schema,
        &actor,
        LOAD_SUBTITLES_QUERY,
        serde_json::json!({ "itemId": movie_id.to_string() }),
    )
    .await?;
    let subtitles = json["subtitles"].as_array().expect("subtitle array");
    assert_eq!(subtitles.len(), 1);
    assert_eq!(subtitles[0]["itemId"], movie_id.to_string());
    assert_eq!(subtitles[0]["mediaSourceId"], media_source_id.to_string());
    assert_eq!(subtitles[0]["streamIndex"], 2);
    assert_eq!(subtitles[0]["language"], "eng");
    assert_eq!(subtitles[0]["format"], "vtt");
    assert_eq!(subtitles[0]["deliveryKind"], "EMBEDDED_TEXT");
    assert_eq!(subtitles[0]["status"], "READY");
    assert_eq!(
        subtitles[0]["url"],
        format!("/artifacts/subtitles/{media_source_id}/2/stream.vtt")
    );

    let trickplay_json = execute_client_core_operation(
        &schema,
        &actor,
        LOAD_TRICKPLAY_TILES_QUERY,
        serde_json::json!({
            "itemId": movie_id.to_string(),
            "mediaSourceId": null,
            "width": 320,
        }),
    )
    .await?;
    let trickplay = &trickplay_json["trickplayTiles"];
    assert_eq!(trickplay["itemId"], movie_id.to_string());
    assert_eq!(trickplay["mediaSourceId"], media_source_id.to_string());
    assert_eq!(trickplay["status"], "READY");
    assert_eq!(trickplay["thumbnailWidthPx"], 320);
    assert_eq!(trickplay["thumbnailHeightPx"], 180);
    assert_eq!(trickplay["tileColumns"], 10);
    assert_eq!(trickplay["tileRows"], 10);
    assert_eq!(trickplay["intervalMs"], 10000);
    assert_eq!(trickplay["thumbnailCount"], 1);
    assert_eq!(trickplay["tileCount"], 1);
    assert_eq!(
        trickplay["tileUrlTemplate"],
        format!("/artifacts/trickplay/{media_source_id}/320/{{tileIndex}}.jpg")
    );

    let seek_json = execute_client_core_operation(
        &schema,
        &actor,
        LOAD_SEEK_ARTIFACT_QUERY,
        serde_json::json!({
            "itemId": movie_id.to_string(),
            "mediaSourceId": null,
        }),
    )
    .await?;
    let seek = &seek_json["seekArtifact"];
    assert_eq!(seek["itemId"], movie_id.to_string());
    assert_eq!(seek["mediaSourceId"], media_source_id.to_string());
    assert_eq!(seek["status"], "READY");
    assert_eq!(seek["firstKeyframeMs"], 0);
    assert_eq!(seek["lastKeyframeMs"], 20000);
    assert_eq!(seek["maxKeyframeGapMs"], 10000);
    assert!(seek["updatedAtMs"].as_u64().is_some_and(|value| value > 0));
    assert!(seek["failedAtMs"].is_null());

    let seek_counts_json = execute_client_core_operation(
        &schema,
        &actor,
        LOAD_SEEK_ARTIFACT_COUNTS_QUERY,
        serde_json::json!({ "rootId": null }),
    )
    .await?;
    assert_eq!(seek_counts_json["seekArtifactCounts"]["ready"], 1);
    assert_eq!(seek_counts_json["seekArtifactCounts"]["pending"], 0);
    assert_eq!(seek_counts_json["seekArtifactCounts"]["failed"], 0);

    let mut subtitle_artifacts_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(ARTIFACT_EVENTS_SUBSCRIPTION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "filter": {}
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        ),
    );
    let subtitle_artifacts_next =
        listen(async move { subtitle_artifacts_stream.next().await }).await;

    let subtitle_artifacts_json = execute_client_core_operation(
        &schema,
        &actor,
        DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
        serde_json::json!({ "limit": 4 }),
    )
    .await?;
    let subtitle_artifacts = &subtitle_artifacts_json["derivePendingSubtitleArtifacts"];
    assert_eq!(subtitle_artifacts["attemptedTracks"], 0);
    assert_eq!(subtitle_artifacts["readyTracks"], 0);
    assert_eq!(subtitle_artifacts["failedTracks"], 0);
    assert!(subtitle_artifacts["lastMediaSourceId"].is_null());

    let subtitle_artifacts_event_response =
        tokio::time::timeout(Duration::from_secs(2), subtitle_artifacts_next)
            .await??
            .context("subtitle artifacts derived event response")?;
    assert!(
        subtitle_artifacts_event_response.errors.is_empty(),
        "{:?}",
        subtitle_artifacts_event_response.errors
    );
    let subtitle_artifacts_event_json = subtitle_artifacts_event_response.data.into_json()?;
    let subtitle_artifacts_event = &subtitle_artifacts_event_json["artifactEvents"];
    assert_eq!(
        subtitle_artifacts_event["eventKind"],
        "SUBTITLE_ARTIFACTS_DERIVED"
    );
    assert_eq!(
        subtitle_artifacts_event["subtitleArtifacts"]["attemptedTracks"],
        0
    );
    assert!(subtitle_artifacts_event["subtitleArtifacts"]["lastMediaSourceId"].is_null());
    let subtitle_artifacts_event = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 100)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC)
        .context("subtitle artifacts derived event log entry")?;
    let subtitle_artifacts_payload: LibrarySubtitleArtifactsDerived =
        serde_json::from_value(subtitle_artifacts_event.payload)?;
    assert_eq!(subtitle_artifacts_payload.attempted_tracks, 0);
    assert_eq!(subtitle_artifacts_payload.ready_tracks, 0);
    assert_eq!(subtitle_artifacts_payload.failed_tracks, 0);
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC)
    );

    let mut seek_artifacts_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(ARTIFACT_EVENTS_SUBSCRIPTION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "filter": {}
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        ),
    );
    let seek_artifacts_next = listen(async move { seek_artifacts_stream.next().await }).await;

    let seek_artifacts_json = execute_client_core_operation(
        &schema,
        &actor,
        DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION,
        serde_json::json!({ "limit": 4 }),
    )
    .await?;
    let seek_artifacts = &seek_artifacts_json["derivePendingSeekArtifacts"];
    let attempted_seek_sources = seek_artifacts["attemptedSources"]
        .as_u64()
        .context("attempted seek sources")?;
    let ready_seek_sources = seek_artifacts["readySources"]
        .as_u64()
        .context("ready seek sources")?;
    let failed_seek_sources = seek_artifacts["failedSources"]
        .as_u64()
        .context("failed seek sources")?;
    assert_eq!(
        attempted_seek_sources,
        ready_seek_sources + failed_seek_sources
    );
    if attempted_seek_sources == 0 {
        assert!(seek_artifacts["lastMediaSourceId"].is_null());
    } else {
        seek_artifacts["lastMediaSourceId"]
            .as_str()
            .context("last seek media source id")?;
    }

    let seek_artifacts_event_response =
        tokio::time::timeout(Duration::from_secs(2), seek_artifacts_next)
            .await??
            .context("seek artifacts derived event response")?;
    assert!(
        seek_artifacts_event_response.errors.is_empty(),
        "{:?}",
        seek_artifacts_event_response.errors
    );
    let seek_artifacts_event_json = seek_artifacts_event_response.data.into_json()?;
    let seek_artifacts_event = &seek_artifacts_event_json["artifactEvents"];
    assert_eq!(seek_artifacts_event["eventKind"], "SEEK_ARTIFACTS_DERIVED");
    assert_eq!(
        seek_artifacts_event["seekArtifacts"]["attemptedSources"],
        seek_artifacts["attemptedSources"]
    );
    assert_eq!(
        seek_artifacts_event["seekArtifacts"]["readySources"],
        seek_artifacts["readySources"]
    );
    assert_eq!(
        seek_artifacts_event["seekArtifacts"]["failedSources"],
        seek_artifacts["failedSources"]
    );
    assert_eq!(
        seek_artifacts_event["seekArtifacts"]["lastMediaSourceId"],
        seek_artifacts["lastMediaSourceId"]
    );
    let seek_artifacts_event = app
        .datastore()
        .event_log_store()
        .list_events_after(0, 100)?
        .into_iter()
        .rev()
        .find(|event| event.topic.0 == LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC)
        .context("seek artifacts derived event log entry")?;
    let seek_artifacts_payload: LibrarySeekArtifactsDerived =
        serde_json::from_value(seek_artifacts_event.payload)?;
    assert_eq!(
        u64::from(seek_artifacts_payload.attempted_sources),
        attempted_seek_sources
    );
    assert_eq!(
        u64::from(seek_artifacts_payload.ready_sources),
        ready_seek_sources
    );
    assert_eq!(
        u64::from(seek_artifacts_payload.failed_sources),
        failed_seek_sources
    );
    assert_eq!(
        seek_artifacts_payload
            .last_media_source_id
            .map(|id| id.to_string()),
        seek_artifacts["lastMediaSourceId"]
            .as_str()
            .map(ToOwned::to_owned)
    );
    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC)
    );

    let router = support::with_approved_client(
        &app,
        build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4601,
        )))),
    )?;
    let unauthenticated = router
        .clone()
        .oneshot(
            HttpRequest::builder()
                .uri(format!(
                    "/artifacts/subtitles/{media_source_id}/2/stream.vtt"
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let artifact = router
        .clone()
        .oneshot(
            HttpRequest::builder()
                .uri(format!(
                    "/artifacts/subtitles/{media_source_id}/2/stream.vtt"
                ))
                .header("authorization", format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(artifact.status(), StatusCode::OK);
    let body = to_bytes(artifact.into_body(), usize::MAX).await?;
    let text = String::from_utf8(body.to_vec())?;
    assert!(text.starts_with("WEBVTT"));
    assert!(text.contains("Hello"));

    let unauthenticated_tile = router
        .clone()
        .oneshot(
            HttpRequest::builder()
                .uri(format!("/artifacts/trickplay/{media_source_id}/320/0.jpg"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated_tile.status(), StatusCode::UNAUTHORIZED);

    let tile = router
        .oneshot(
            HttpRequest::builder()
                .uri(format!("/artifacts/trickplay/{media_source_id}/320/0.jpg"))
                .header("authorization", format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(tile.status(), StatusCode::OK);
    let tile_body = to_bytes(tile.into_body(), usize::MAX).await?;
    assert_eq!(tile_body.as_ref(), fake_trickplay_tile_bytes());
    Ok(())
}

async fn delete_subtitle_artifact_graphql_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (actor, _access_token) = authenticated_actor_and_token(&app)?;
    let (movie_id, media_source_id) = seed_ready_external_subtitle_artifact(&app, root)?;
    let schema = build_schema(app.clone());
    let movie_id_text = movie_id.to_string();
    let media_source_id_text = media_source_id.to_string();

    let mut library_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(
                r#"
                subscription {
                  libraryEvents {
                    eventKind
                    rootId
                    subtitleArtifactDeleted {
                      itemId
                      libraryRootId
                      mediaSourceId
                      streamIndex
                    }
                  }
                }
                "#,
            )
            .data(RequestActor {
                actor: actor.clone(),
            }),
        ),
    );
    let library_next_response = listen(async move { library_stream.next().await }).await;
    let mut artifact_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(ARTIFACT_EVENTS_SUBSCRIPTION)
                .variables(async_graphql::Variables::from_json(serde_json::json!({
                    "filter": {
                        "itemId": movie_id_text.clone(),
                    }
                })))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        ),
    );
    let artifact_next_response = listen(async move { artifact_stream.next().await }).await;

    let delete_json = execute_client_core_operation(
        &schema,
        &actor,
        DELETE_SUBTITLE_ARTIFACT_MUTATION,
        serde_json::json!({
            "input": {
                "itemId": movie_id_text,
                "streamIndex": 5,
            }
        }),
    )
    .await?;
    let payload = &delete_json["deleteSubtitleArtifact"];
    assert_eq!(payload["deleted"], true);
    let subtitles = payload["subtitles"].as_array().expect("subtitle array");
    assert!(
        subtitles
            .iter()
            .all(|subtitle| subtitle["streamIndex"] != 5)
    );
    assert!(
        subtitles
            .iter()
            .any(|subtitle| subtitle["streamIndex"] == 2)
    );

    let event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), library_next_response)
            .await??
            .context("typed subtitle artifact deleted event response")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["libraryEvents"];
    assert_eq!(event["eventKind"], "SUBTITLE_ARTIFACT_DELETED");
    assert!(event["rootId"].as_str().is_some());
    assert_eq!(
        event["rootId"],
        event["subtitleArtifactDeleted"]["libraryRootId"]
    );
    assert_eq!(event["subtitleArtifactDeleted"]["itemId"], movie_id_text);
    assert_eq!(
        event["subtitleArtifactDeleted"]["mediaSourceId"],
        media_source_id_text
    );
    assert_eq!(event["subtitleArtifactDeleted"]["streamIndex"], 5);

    let artifact_event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), artifact_next_response)
            .await??
            .context("artifact subtitle artifact deleted event response")?;
    assert!(
        artifact_event_response.errors.is_empty(),
        "{:?}",
        artifact_event_response.errors
    );
    let artifact_event_json = artifact_event_response.data.into_json()?;
    let artifact_event = &artifact_event_json["artifactEvents"];
    assert_eq!(artifact_event["eventKind"], "SUBTITLE_ARTIFACT_DELETED");
    assert_eq!(artifact_event["itemId"], movie_id_text);
    assert_eq!(artifact_event["mediaSourceId"], media_source_id_text);
    assert_eq!(artifact_event["subtitleArtifactDeleted"]["streamIndex"], 5);

    let history_json = execute_client_core_operation(
        &schema,
        &actor,
        ARTIFACT_EVENT_HISTORY_QUERY,
        serde_json::json!({
            "input": {
                "afterSequence": 0,
                "limit": 10,
                "filter": {
                    "itemId": movie_id_text.clone()
                }
            }
        }),
    )
    .await?;
    let history = history_json["artifactEventHistory"]
        .as_array()
        .context("artifact event history")?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["eventKind"], "SUBTITLE_ARTIFACT_DELETED");
    assert_eq!(history[0]["itemId"], movie_id_text);
    assert_eq!(history[0]["mediaSourceId"], media_source_id_text);
    assert_eq!(history[0]["subtitleArtifactDeleted"]["streamIndex"], 5);

    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC)
    );

    Ok(())
}

fn fake_trickplay_tile_bytes() -> &'static [u8] {
    b"\xff\xd8volt native trickplay\xff\xd9"
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
