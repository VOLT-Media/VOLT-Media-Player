#[path = "support/listen.rs"]
mod listen;
use listen::listen;

mod support;

use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use async_graphql::Request as GraphqlRequest;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use tempfile::tempdir;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::context::RequestActor;
use volt_server_api::{build_router, build_schema};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn test_config(root: &std::path::Path) -> Result<AppConfig> {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.trickplay_artifacts_dir = root.join("trickplay-artifacts");
    config.media_ffmpeg_path = Some(fake_ffmpeg(root)?);
    Ok(config)
}

fn router(app: Arc<App>) -> axum::Router {
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    support::with_approved_client(&app, router).expect("approve test client")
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

fn stub_technical_details() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
        duration_ms: Some(210_000),
        container: Some("mp4".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("High".to_string()),
        video_level: Some("4.1".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: None,
        video_display_aspect_ratio: None,
        video_is_anamorphic: None,
        video_chroma_subsampling: None,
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
        bitrate_bps: Some(256_000),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn seed_media(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let movie_id = seed_pending_trickplay_media(app, &actor, root)?;
    let report = app.derive_pending_trickplay_artifacts(&actor, 10)?;
    assert_eq!(report.attempted_sources, 1);
    assert_eq!(report.ready_sources, 1);
    Ok(movie_id)
}

fn seed_pending_trickplay_media(
    app: &Arc<App>,
    actor: &ActorContext,
    root: &std::path::Path,
) -> Result<String> {
    let library_path = root.join("movies");
    create_media_file(
        &library_path,
        "Trickplay (2026).mp4",
        b"volt trickplay bytes",
    )?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Trickplay".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;
    let movie = repository
        .list_movies(&[root.id])?
        .into_iter()
        .next()
        .context("resolved media item")?;
    Ok(movie.id.to_string())
}

async fn get(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
    Ok((status, headers, body))
}

#[tokio::test(flavor = "multi_thread")]
async fn trickplay_routes_should_serve_playlist_and_tile() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        trickplay_routes_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn derive_pending_trickplay_artifacts_graphql_emits_event_and_exposes_tiles() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        derive_pending_trickplay_artifacts_graphql_case(config, &root, expected_engine).await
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
        test_config(temp.path())?,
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
        eprintln!("skipping PostgreSQL trickplay route smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_trickplay_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path())?;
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

async fn trickplay_routes_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "trickplay-compat-owner")?;
    let item_id = seed_media(&app, &token, root)?;
    let router = router(app);

    let (status, _headers, _body) = get(
        router.clone(),
        &format!("/Videos/{item_id}/Trickplay/320/tiles.m3u8"),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, headers, body) = get(
        router.clone(),
        &format!("/Videos/{item_id}/Trickplay/320/tiles.m3u8"),
        Some(&token),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[CONTENT_TYPE].to_str()?,
        "application/vnd.apple.mpegurl"
    );
    let playlist = String::from_utf8(body)?;
    assert!(playlist.contains("#EXT-X-IMAGES-ONLY"));
    assert!(playlist.contains("#EXT-X-TILES:RESOLUTION=320x180,LAYOUT=10x10,DURATION=10"));
    assert!(playlist.contains(&format!("0.jpg?MediaSourceId=")));
    assert!(playlist.contains(&format!("ApiKey={token}")));

    let (tile_status, tile_headers, tile_body) = get(
        router,
        &format!("/Videos/{item_id}/Trickplay/320/0.jpg?ApiKey={token}"),
        None,
    )
    .await?;
    assert_eq!(tile_status, StatusCode::OK);
    assert_eq!(tile_headers[CONTENT_TYPE].to_str()?, "image/jpeg");
    assert_eq!(tile_body, fake_jpeg_bytes());

    Ok(())
}

async fn derive_pending_trickplay_artifacts_graphql_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "trickplay-graphql-owner")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let item_id = seed_pending_trickplay_media(&app, &actor, root)?;
    let schema = build_schema(app);

    let mut library_stream = Box::pin(
        schema.clone().execute_stream(
            GraphqlRequest::new(
                r#"
            subscription {
              libraryEvents {
                eventKind
                trickplayArtifacts {
                  attemptedSources
                  readySources
                  failedSources
                  lastMediaSourceId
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

    let derive_response = schema
        .execute(
            GraphqlRequest::new(
                r#"
                mutation {
                  derivePendingTrickplayArtifacts(limit: 10) {
                    attemptedSources
                    readySources
                    failedSources
                    lastMediaSourceId
                  }
                }
                "#,
            )
            .data(RequestActor {
                actor: actor.clone(),
            }),
        )
        .await;

    assert!(
        derive_response.errors.is_empty(),
        "{:?}",
        derive_response.errors
    );
    let derive_json = derive_response.data.into_json()?;
    let derive_report = &derive_json["derivePendingTrickplayArtifacts"];
    assert_eq!(derive_report["attemptedSources"], 1);
    assert_eq!(derive_report["readySources"], 1);
    assert_eq!(derive_report["failedSources"], 0);
    assert!(derive_report["lastMediaSourceId"].as_str().is_some());

    let event_response =
        tokio::time::timeout(std::time::Duration::from_secs(2), library_next_response)
            .await??
            .context("typed trickplay artifact event response")?;
    assert!(
        event_response.errors.is_empty(),
        "{:?}",
        event_response.errors
    );
    let event_json = event_response.data.into_json()?;
    let event = &event_json["libraryEvents"];
    assert_eq!(event["eventKind"], "TRICKPLAY_ARTIFACTS_DERIVED");
    assert_eq!(event["trickplayArtifacts"]["attemptedSources"], 1);
    assert_eq!(event["trickplayArtifacts"]["readySources"], 1);
    assert_eq!(event["trickplayArtifacts"]["failedSources"], 0);
    assert!(
        event["trickplayArtifacts"]["lastMediaSourceId"]
            .as_str()
            .is_some()
    );

    let tiles_response = schema
        .execute(
            GraphqlRequest::new(format!(
                r#"
                query {{
                  trickplayTiles(itemId: "{item_id}", width: 320) {{
                    itemId
                    status
                    thumbnailWidthPx
                    tileCount
                    tileUrlTemplate
                  }}
                }}
                "#,
            ))
            .data(RequestActor { actor }),
        )
        .await;
    assert!(
        tiles_response.errors.is_empty(),
        "{:?}",
        tiles_response.errors
    );
    let tiles_json = tiles_response.data.into_json()?;
    let tiles = &tiles_json["trickplayTiles"];
    assert_eq!(tiles["itemId"], item_id);
    assert_eq!(tiles["status"], "READY");
    assert_eq!(tiles["thumbnailWidthPx"], 320);
    assert_eq!(tiles["tileCount"], 1);
    assert!(
        tiles["tileUrlTemplate"]
            .as_str()
            .is_some_and(|value| value.contains("/artifacts/trickplay/"))
    );

    Ok(())
}

fn fake_ffmpeg(root: &std::path::Path) -> Result<std::path::PathBuf> {
    let path = root.join("fake-ffmpeg");
    std::fs::write(
        &path,
        r#"#!/bin/sh
case "$1" in
  -version)
    echo "ffmpeg version volt-test"
    exit 0
    ;;
  -encoders|-decoders|-filters|-muxers)
    echo "h264"
    echo "mjpeg"
    echo "tile"
    echo "scale"
    exit 0
    ;;
  -h)
    echo "muxer=hls"
    exit 0
    ;;
esac
last=""
for arg in "$@"; do
  last="$arg"
done
dir=$(dirname "$last")
mkdir -p "$dir"
printf '\377\330volt trickplay\377\331' > "$dir/0.jpg"
exit 0
"#,
    )?;
    #[cfg(unix)]
    {
        let mut permissions = std::fs::metadata(&path)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions)?;
    }
    Ok(path)
}

fn fake_jpeg_bytes() -> Vec<u8> {
    b"\xff\xd8volt trickplay\xff\xd9".to_vec()
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
