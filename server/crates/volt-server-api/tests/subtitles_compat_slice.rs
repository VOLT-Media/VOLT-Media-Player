use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{MediaSourceId, MovieId};
use volt_model::library::{
    LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
};
use volt_server_api::context::RequestActor;
use volt_server_api::{build_router, build_schema};
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.subtitle_artifacts_dir = root.join("artifacts").join("subtitles");
    config
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-api-subtitles-sql".to_string());
        return thread
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("subtitle datastore thread panicked"))?;
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(future)
}

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "subtitle-compat".to_string(),
            name: "Subtitle Compat".to_string(),
            platform: "test".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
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

    let movie_id_text = movie_id.to_string();
    let media_source_id_text = media_source_id.to_string();
    let library_root_id_text = library_root.id.to_string();
    let source_path_text = source_path.display().to_string();
    let artifact_path_text = artifact_path.display().to_string();
    let source_size = i64::try_from(std::fs::metadata(&source_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id_for_source = movie_id_text.clone();
        let library_root_id_for_source = library_root_id_text.clone();
        let media_source_id_for_artifact = media_source_id_text.clone();
        let source_path_for_artifact = source_path_text.clone();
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
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok((movie_id, media_source_id))
}

fn seed_external_subtitle_artifact(
    app: &App,
    root: &std::path::Path,
) -> Result<(
    MovieId,
    MediaSourceId,
    std::path::PathBuf,
    std::path::PathBuf,
)> {
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(app, root)?;
    let sidecar_path = root.join("library").join("Arrival (2016).eng.srt");
    std::fs::write(&sidecar_path, "1\n00:00:01,000 --> 00:00:02,000\nHello\n")?;
    let artifact_path = root
        .join("artifacts")
        .join("subtitles")
        .join(media_source_id.to_string())
        .join("1000000.vtt");
    std::fs::write(
        &artifact_path,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n",
    )?;

    let media_source_id_text = media_source_id.to_string();
    let sidecar_path_text = sidecar_path.display().to_string();
    let artifact_path_text = artifact_path.display().to_string();
    let now_ms = i64::try_from(TimestampMs::now().0)?;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                update subtitle_artifacts
                   set stream_index = 1000000,
                       subtitle_source_path = ?1,
                       delivery_kind = 'external_text',
                       artifact_path = ?2,
                       updated_at_ms = ?3
                 where media_source_id = ?4
                   and stream_index = 2
                ",
            )
            .bind(sidecar_path_text)
            .bind(artifact_path_text)
            .bind(now_ms)
            .bind(media_source_id_text)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "
                update subtitle_artifacts
                   set stream_index = 1000000,
                       subtitle_source_path = $1,
                       delivery_kind = 'external_text',
                       artifact_path = $2,
                       updated_at_ms = $3
                 where media_source_id = $4
                   and stream_index = 2
                ",
            )
            .bind(&sidecar_path_text)
            .bind(&artifact_path_text)
            .bind(now_ms)
            .bind(&media_source_id_text)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        anyhow::bail!("no active datastore service");
    }

    Ok((movie_id, media_source_id, sidecar_path, artifact_path))
}

#[tokio::test]
async fn remote_subtitle_routes_should_report_empty_provider_set_for_known_video() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        remote_subtitle_routes_case(config, &root, expected_engine).await
    })
    .await
}

async fn remote_subtitle_routes_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let (movie_id, _) = seed_ready_subtitle_artifact(&app, media_root)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/Items/{movie_id}/RemoteSearch/Subtitles/eng?IsPerfectMatch=true"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let subtitles: Value = serde_json::from_slice(&body)?;
    assert_eq!(subtitles.as_array().map(Vec::len), Some(0));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/Items/{movie_id}/RemoteSearch/Subtitles/provider-empty"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/Providers/Subtitles/Subtitles/provider-empty")
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn upload_subtitle_should_create_external_subtitle_artifact() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        upload_subtitle_case(config, &root, expected_engine).await
    })
    .await
}

async fn upload_subtitle_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let schema = build_schema(app.clone());
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(&app, media_root)?;
    let sidecar_path = media_root
        .join("library")
        .join("Arrival (2016).eng.forced.sdh.srt");
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/{movie_id}/Subtitles"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/{movie_id}/Subtitles"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/{movie_id}/Subtitles"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let mut library_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(
                r#"
                subscription {
                  libraryEvents {
                    eventKind
                    rootId
                    subtitleArtifactUploaded {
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
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/{movie_id}/Subtitles"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Videos/{movie_id}/Subtitles"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "Language": "ENG",
                    "Format": "srt",
                    "IsForced": true,
                    "IsHearingImpaired": true,
                    "Data": "MQowMDowMDowMSwwMDAgLS0+IDAwOjAwOjAyLDAwMApVcGxvYWRlZAo="
                }))?))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(
        sidecar_path.exists(),
        "expected uploaded subtitle sidecar to be saved"
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), library_next_response)
        .await??
        .context("typed subtitle artifact uploaded event response")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["libraryEvents"];
    assert_eq!(event["eventKind"], "SUBTITLE_ARTIFACT_UPLOADED");
    assert!(event["rootId"].as_str().is_some());
    assert_eq!(
        event["rootId"],
        event["subtitleArtifactUploaded"]["libraryRootId"]
    );
    assert_eq!(
        event["subtitleArtifactUploaded"]["itemId"],
        movie_id.to_string()
    );
    assert_eq!(
        event["subtitleArtifactUploaded"]["mediaSourceId"],
        media_source_id.to_string()
    );
    assert_eq!(event["subtitleArtifactUploaded"]["streamIndex"], 1_000_000);

    assert_eq!(
        app.datastore()
            .event_log_store()
            .list_topics()
            .await?
            .last()
            .map(String::as_str),
        Some(LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC)
    );

    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/Videos/{movie_id}/{media_source_id}/Subtitles/1000000/Stream.vtt"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let text = String::from_utf8(body.to_vec())?;
    assert!(text.starts_with("WEBVTT"));
    assert!(text.contains("Uploaded"));
    Ok(())
}

#[tokio::test]
async fn delete_subtitle_should_remove_external_subtitle_files() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        delete_subtitle_case(config, &root, expected_engine).await
    })
    .await
}

async fn delete_subtitle_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let actor = app.authenticate_access_token(&access_token, false)?;
    let schema = build_schema(app.clone());
    let (movie_id, media_source_id, sidecar_path, artifact_path) =
        seed_external_subtitle_artifact(&app, media_root)?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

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
    let library_next_response = tokio::spawn(async move { library_stream.next().await });
    tokio::task::yield_now().await;

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Videos/{movie_id}/Subtitles/1000000"))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(
        !sidecar_path.exists(),
        "expected external subtitle sidecar to be deleted"
    );
    assert!(
        !artifact_path.exists(),
        "expected derived subtitle artifact to be deleted"
    );
    let event_response = tokio::time::timeout(Duration::from_secs(2), library_next_response)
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
    assert_eq!(
        event["subtitleArtifactDeleted"]["itemId"],
        movie_id.to_string()
    );
    assert_eq!(
        event["subtitleArtifactDeleted"]["mediaSourceId"],
        media_source_id.to_string()
    );
    assert_eq!(event["subtitleArtifactDeleted"]["streamIndex"], 1_000_000);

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

#[tokio::test]
async fn fallback_font_routes_should_match_empty_font_configuration() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        fallback_font_routes_case(config, &root, expected_engine).await
    })
    .await
}

async fn fallback_font_routes_case(
    config: AppConfig,
    _media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/FallbackFont/Fonts")
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = to_bytes(response.into_body(), 8192).await?;
    let fonts: Value = serde_json::from_slice(&body)?;
    assert_eq!(fonts.as_array().map(Vec::len), Some(0));

    let response = router
        .oneshot(
            Request::builder()
                .uri("/FallbackFont/Fonts/Inter.ttf")
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    assert!(body.is_empty());
    Ok(())
}

#[tokio::test]
async fn subtitle_stream_should_accept_bearer_and_api_key_auth() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        subtitle_stream_case(config, &root, expected_engine).await
    })
    .await
}

async fn subtitle_stream_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(&app, media_root)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/Videos/{movie_id}/{media_source_id}/Subtitles/2/Stream.vtt"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/vtt; charset=utf-8")
    );
    let body = to_bytes(response.into_body(), 8192).await?;
    let text = String::from_utf8(body.to_vec())?;
    assert!(text.contains("Hello"));

    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/Videos/{movie_id}/{media_source_id}/Subtitles/2/0/Stream.vtt?EndPositionTicks=20000000&AddVttTimeMap=true&ApiKey={access_token}"
                ))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let text = String::from_utf8(body.to_vec())?;
    assert!(text.contains("X-TIMESTAMP-MAP=MPEGTS:900000"));
    Ok(())
}

#[tokio::test]
async fn subtitle_manifest_should_emit_jellyfin_style_stream_entries() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        subtitle_manifest_case(config, &root, expected_engine).await
    })
    .await
}

async fn subtitle_manifest_case(
    config: AppConfig,
    media_root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let access_token = owner_access_token(&app)?;
    let (movie_id, media_source_id) = seed_ready_subtitle_artifact(&app, media_root)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/Videos/{movie_id}/{media_source_id}/Subtitles/2/subtitles.m3u8?SegmentLength=15"
                ))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );
    let body = to_bytes(response.into_body(), 8192).await?;
    let text = String::from_utf8(body.to_vec())?;
    assert!(text.contains("#EXT-X-TARGETDURATION:15"));
    assert!(text.contains("stream.vtt?CopyTimestamps=true&AddVttTimeMap=true"));
    assert!(text.contains(&format!("ApiKey={access_token}")));
    Ok(())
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
        eprintln!("skipping PostgreSQL subtitle smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let schema = format!("volt_api_subtitles_{}", uuid::Uuid::now_v7().simple());
    let admin_pool = create_postgres_schema(&raw_url, &schema).await?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path().to_path_buf(), DatastoreEngine::Postgres).await
    }
    .await;

    drop_postgres_schema(&admin_pool, &schema).await?;

    result
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

async fn create_postgres_schema(raw_url: &str, schema: &str) -> Result<sqlx::PgPool> {
    let admin_pool = sqlx::PgPool::connect(raw_url)
        .await
        .context("connect to postgres admin URL")?;
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;
    Ok(admin_pool)
}

async fn drop_postgres_schema(admin_pool: &sqlx::PgPool, schema: &str) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(admin_pool)
    .await
    .context("drop postgres test schema")?;
    Ok(())
}
