//! Downloads for phones, with real files and the real ffmpeg.

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use serde_json::{Value, json};
use support::{approved_client_token, run_datastore_case, with_approved_client};
use tokio::sync::watch;
use tower::ServiceExt;
use volt_model::identity::access::{AssignableRole, LibraryAction, ScopedResourceKind};
use volt_model::identity::policy::UserPolicy;
use volt_server_api::build_router;
use volt_server_core::identity::model::{
    CreateUserCommand, DeviceRegistration, GrantScopedEntitlementCommand, ScopedEntitlement,
    SignInCommand,
};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::{App, AppConfig};

const CLIP_SECS: u32 = 100;
const SUBTITLES: &str = "1\n00:00:01,000 --> 00:00:04,000\nBonjour\n";

fn ffmpeg(args: &[&str]) -> Result<()> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .output()?;
    ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    Ok(())
}

/// An MKV with surround sound and subtitles inside and beside it, which no iPhone opens,
/// and an MP4 that every phone opens.
fn make_library(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let subtitles = folder.join("Arrival (2016).fr.srt");
    std::fs::write(&subtitles, SUBTITLES)?;
    let picture = format!("testsrc2=s=320x180:r=10:d={CLIP_SECS}");
    let sound = format!("sine=d={CLIP_SECS}");
    let mkv = folder.join("Arrival (2016).mkv").display().to_string();
    ffmpeg(&[
        "-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound, "-i",
        &subtitles.display().to_string(), "-map", "0", "-map", "1", "-map", "1", "-map", "2",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a:0", "dca",
        "-strict", "-2", "-ac:a:0", "6", "-c:a:1", "aac", "-c:s", "srt", "-metadata:s:a:0",
        "language=eng", "-metadata:s:a:1", "language=fre", "-metadata:s:s:0", "language=eng", &mkv,
    ])?;
    let mp4 = folder.join("Dune (2021).mp4").display().to_string();
    ffmpeg(&[
        "-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound, "-c:v", "libx264", "-preset",
        "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", &mp4,
    ])
}

fn phone_profile() -> Value {
    json!({
        "browserFamily": "volt_avplayer",
        "supportedDirectPlayContainers": ["mp4", "m4v", "mov"],
        "supportedVideoCodecs": [
            {"codec": "h264", "profiles": ["baseline", "main", "high"]},
            {"codec": "hevc", "profiles": ["main", "main10"]}
        ],
        "supportedAudioCodecs": [{"codec": "aac", "maxChannels": 8}, {"codec": "ac3", "maxChannels": 6}],
        "supportsTextSubtitles": true,
        "supportsImageSubtitles": false,
        "supportsHdr": false,
        "supportsDolbyVision": false,
        "maxWidth": 3840,
        "maxHeight": 2160,
        "supportsHlsFmp4": true
    })
}

fn sign_in(app: &App, username: &str, device: &str) -> Result<String> {
    Ok(app
        .sign_in(SignInCommand {
            username: username.to_string(),
            password: "secret-password".to_string(),
            device: DeviceRegistration {
                client_device_id: device.to_string(),
                name: "Phone".to_string(),
                platform: "ios".to_string(),
            },
            request_is_remote: false,
        })?
        .access_token)
}

fn repository(app: &App) -> Result<StoreLibraryRepository> {
    let datastore = app
        .datastore()
        .sqlite_services()
        .map(|services| services.datastore())
        .or_else(|| app.datastore().postgres_services().map(|services| services.datastore()));
    Ok(StoreLibraryRepository::new(datastore.context("no datastore")?))
}

struct Server {
    app: Arc<App>,
    router: Router,
    mkv: String,
    mp4: String,
    viewer_token: String,
    viewer_id: volt_model::identity::ids::UserId,
    stop: watch::Sender<bool>,
}

fn start(config: AppConfig) -> Result<(Arc<App>, Router, watch::Sender<bool>)> {
    let app = Arc::new(App::new(config)?);
    let peer = MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000)));
    let router = with_approved_client(&app, build_router(app.clone()).layer(peer))?;
    let (stop, stopped) = watch::channel(false);
    app.spawn_server_background_tasks(stopped);
    Ok((app, router, stop))
}

async fn server(config: AppConfig, root: &Path) -> Result<Server> {
    let (app, router, stop) = start(config)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let owner = app.authenticate_access_token(&sign_in(&app, "owner", "owner-pc")?, false)?;
    let folder = root.join("films");
    make_library(&folder)?;
    let library = app.add_library_root(
        &owner,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: folder.display().to_string(),
            collection_type: Some("movies".to_string()),
        },
    )?;
    app.scan_library_root(&owner, library.id)?;
    app.probe_pending_library_sources(&owner, 10)?;
    app.resolve_pending_library_metadata(&owner, 10)?;
    let movies = repository(&app)?.list_movies(&[library.id])?;
    let find = |title: &str| {
        movies
            .iter()
            .find(|movie| movie.title.starts_with(title))
            .map(|movie| format!("movie:{}", movie.id))
            .with_context(|| format!("{title} is not in the library"))
    };
    let viewer = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    for action in [LibraryAction::Browse, LibraryAction::Play, LibraryAction::Download] {
        app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
            user_id: viewer.id,
            resource_kind: ScopedResourceKind::Library,
            resource_id: library.id.to_string(),
            entitlement: ScopedEntitlement::Library(action),
        })?;
    }
    Ok(Server {
        mkv: find("Arrival")?,
        mp4: find("Dune")?,
        viewer_token: sign_in(&app, "viewer", "viewer-phone")?,
        viewer_id: viewer.id,
        app,
        router,
        stop,
    })
}

async fn send(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(header::HeaderName, &str)],
) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    let response = router.clone().oneshot(request.body(Body::empty())?).await?;
    let (parts, body) = response.into_parts();
    Ok((parts.status, parts.headers, to_bytes(body, usize::MAX).await?.to_vec()))
}

async fn graphql(router: &Router, token: &str, query: &str, variables: Value) -> Result<Value> {
    let request = Request::builder()
        .method(Method::POST)
        .uri("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(json!({"query": query, "variables": variables}).to_string()))?;
    let response = router.clone().oneshot(request).await?;
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&body)?)
}

const OPTIONS: &str = "query($refs: [String!]!, $profile: PlaybackProfileInputType!) {
    downloadOptions(itemRefs: $refs, profile: $profile) {
        options { quality estimatedBytes needsPreparing } available message } }";
const START: &str = "mutation($refs: [String!]!, $quality: DownloadQuality!, $profile: PlaybackProfileInputType!) {
    startDownloads(itemRefs: $refs, quality: $quality, profile: $profile) {
        downloads { id url itemRef title container needsPreparing durationMs positionMs } message } }";
const SYNC: &str = "mutation($now: Long!, $entries: [OfflineProgressInput!]!) {
    syncDownloads(deviceNowMs: $now, entries: $entries) {
        itemRef positionMs played updatedAtMs allowed } }";

async fn start_download(server: &Server, item: &str, quality: &str) -> Result<Value> {
    let answer = graphql(
        &server.router,
        &server.viewer_token,
        START,
        json!({"refs": [item], "quality": quality, "profile": phone_profile()}),
    )
    .await?;
    ensure!(answer["errors"].is_null(), "{answer}");
    Ok(answer["data"]["startDownloads"]["downloads"][0].clone())
}

/// Asks like a phone does, until the file is ready.
async fn fetch_when_ready(router: &Router, url: &str) -> Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let (status, headers, body) = send(router, Method::GET, url, &[]).await?;
        match status {
            StatusCode::OK => return Ok(body),
            StatusCode::SERVICE_UNAVAILABLE => {
                assert!(headers.contains_key(header::RETRY_AFTER));
                assert_eq!(serde_json::from_slice::<Value>(&body)?["state"], "PREPARING");
            }
            _ => anyhow::bail!("{status}: {}", String::from_utf8_lossy(&body)),
        }
        ensure!(Instant::now() < deadline, "the file was never ready");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn streams(file: &Path) -> Result<Vec<Value>> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(file)
        .output()?;
    let probe: Value = serde_json::from_slice(&output.stdout)?;
    let seconds: f64 = probe["format"]["duration"].as_str().context("duration")?.parse()?;
    ensure!((seconds - f64::from(CLIP_SECS)).abs() < 1.5, "the file lasts {seconds} seconds");
    Ok(probe["streams"].as_array().context("streams")?.clone())
}

fn now_ms() -> Result<u64> {
    Ok(u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playable_file_is_sent_as_it_is_and_can_be_resumed() -> Result<()> {
    run_datastore_case(|config, root, _| async move {
        let server = server(config, &root).await?;
        let original = std::fs::read(root.join("films/Dune (2021).mp4"))?;
        let download = start_download(&server, &server.mp4, "ORIGINAL").await?;
        assert_eq!(download["needsPreparing"], false);
        assert_eq!(download["title"], "Dune");
        let url = download["url"].as_str().context("url")?;

        let (status, headers, body) = send(&server.router, Method::GET, url, &[]).await?;
        assert_eq!((status, &body), (StatusCode::OK, &original));
        let etag = headers[header::ETAG].to_str()?.to_string();
        let resume = [(header::RANGE, "bytes=1000-"), (header::IF_RANGE, etag.as_str())];
        let (status, _, body) = send(&server.router, Method::GET, url, &resume).await?;
        assert_eq!((status, &body[..]), (StatusCode::PARTIAL_CONTENT, &original[1000..]));
        let stale = [(header::RANGE, "bytes=1000-"), (header::IF_RANGE, "\"old\"")];
        let (status, _, body) = send(&server.router, Method::GET, url, &stale).await?;
        assert_eq!((status, body.len()), (StatusCode::OK, original.len()));

        let id = download["id"].as_str().context("id")?;
        let gone = format!("/media/downloads/{id}");
        assert_eq!(
            send(&server.router, Method::DELETE, &gone, &[]).await?.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(send(&server.router, Method::GET, url, &[]).await?.0, StatusCode::NOT_FOUND);
        assert!(root.join("films/Dune (2021).mp4").is_file());
        server.stop.send_replace(true);
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_film_the_phone_cannot_open_becomes_an_mp4_with_its_sound_and_subtitles() -> Result<()> {
    run_datastore_case(|config, root, _| async move {
        let server = server(config.clone(), &root).await?;
        let options = graphql(
            &server.router,
            &server.viewer_token,
            OPTIONS,
            json!({"refs": [server.mkv], "profile": phone_profile()}),
        )
        .await?;
        let options = &options["data"]["downloadOptions"];
        assert_eq!(options["available"], 1);
        // The clip is already smaller than every reduced quality.
        assert_eq!(options["options"].as_array().map(Vec::len), Some(1), "{options}");
        assert_eq!(options["options"][0]["needsPreparing"], true);

        let download = start_download(&server, &server.mkv, "ORIGINAL").await?;
        assert_eq!(download["container"], "mp4");
        let url = download["url"].as_str().context("url")?;

        // A download outlives a restart of the server.
        server.stop.send_replace(true);
        let (_restarted, router, stop) = start(config)?;
        let body = fetch_when_ready(&router, url).await?;
        let file = root.join("phone.mp4");
        std::fs::write(&file, body)?;
        let streams = streams(&file)?;
        let summary = streams
            .iter()
            .map(|stream| {
                format!(
                    "{} {}",
                    stream["codec_name"].as_str().unwrap_or_default(),
                    stream["tags"]["language"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            ["h264 und", "aac eng", "aac fre", "mov_text eng", "mov_text fre"],
            "the DTS sound is converted, and the film's own language stays first"
        );

        let prepared = root.join("offline-downloads");
        assert_eq!(std::fs::read_dir(&prepared)?.count(), 1);
        let release = url.trim_end_matches("/file");
        send(&router, Method::DELETE, release, &[]).await?;
        assert_eq!(std::fs::read_dir(&prepared)?.count(), 0);
        stop.send_replace(true);
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_from_the_phone_and_from_elsewhere_is_merged_by_time() -> Result<()> {
    run_datastore_case(|config, root, _| async move {
        let server = server(config, &root).await?;
        let sync = |entry: Value, now: u64| {
            let (router, token) = (server.router.clone(), server.viewer_token.clone());
            async move {
                let answer =
                    graphql(&router, &token, SYNC, json!({"now": now, "entries": [entry]})).await?;
                ensure!(answer["errors"].is_null(), "{answer}");
                anyhow::Ok(answer["data"]["syncDownloads"][0].clone())
            }
        };
        let entry = |position: u64, watched_at: u64| {
            json!({"itemRef": server.mp4, "positionMs": position, "durationMs": 100_000,
                   "watchedAtMs": watched_at})
        };
        let viewer = server.app.authenticate_access_token(&server.viewer_token, false)?;
        let media_id = server.mp4.trim_start_matches("movie:");

        // The phone's clock is a day ahead: only the age of its record counts.
        let now = now_ms()?;
        let day = 24 * 60 * 60 * 1000;
        let synced = sync(entry(70_000, now + day - 60_000), now + day).await?;
        assert_eq!(synced["positionMs"], 70_000);
        let watched_at = synced["updatedAtMs"].as_u64().context("time")?;
        assert!((now - 65_000..=now - 55_000).contains(&watched_at), "{watched_at} {now}");
        let bookmark = server.app.playback_bookmark(&viewer, media_id)?.context("bookmark")?;
        assert_eq!(bookmark.position_ms, 70_000);

        // Something watched later on another device wins over an older offline record.
        server.app.set_playback_bookmark_position(&viewer, media_id, 80_000)?;
        let synced = sync(entry(65_000, now - 30_000), now).await?;
        assert_eq!((&synced["positionMs"], &synced["played"]), (&json!(80_000), &json!(false)));

        // Finishing it offline marks it watched and forgets the position.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let now = now_ms()?;
        let synced = sync(entry(97_000, now), now).await?;
        assert_eq!((&synced["positionMs"], &synced["played"]), (&json!(0), &json!(true)));
        assert!(server.app.playback_bookmark(&viewer, media_id)?.is_none());

        // Taking downloads away reaches the phone, and closes links it already has.
        let download = start_download(&server, &server.mp4, "ORIGINAL").await?;
        server.app.set_user_policy(
            &server.app.system_actor(),
            server.viewer_id,
            UserPolicy { download_allowed: false, ..UserPolicy::default() },
        )?;
        let synced = sync(entry(97_000, now), now).await?;
        assert_eq!(synced["allowed"], false);
        let url = download["url"].as_str().context("url")?;
        assert_eq!(send(&server.router, Method::GET, url, &[]).await?.0, StatusCode::FORBIDDEN);
        let refused = graphql(
            &server.router,
            &server.viewer_token,
            START,
            json!({"refs": [server.mp4], "quality": "ORIGINAL", "profile": phone_profile()}),
        )
        .await?;
        assert_eq!(
            refused["errors"][0]["message"],
            "Your account isn't allowed to download this."
        );
        server.stop.send_replace(true);
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_link_needs_an_approved_app_and_a_signed_in_person() -> Result<()> {
    run_datastore_case(|config, root, _| async move {
        let server = server(config, &root).await?;
        let download = start_download(&server, &server.mp4, "ORIGINAL").await?;
        let url = download["url"].as_str().context("url")?;
        let peer = MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000)));
        let bare = build_router(server.app.clone()).layer(peer);
        let status = send(&bare, Method::GET, url, &[]).await?.0;
        assert!(status.is_client_error(), "{status}");
        let client = approved_client_token(&server.app)?;
        let approved = [(header::HeaderName::from_static("x-volt-client"), client.as_str())];
        assert_eq!(send(&bare, Method::GET, url, &approved).await?.0, StatusCode::OK);

        let viewer = server.app.authenticate_access_token(&server.viewer_token, false)?;
        server.app.sign_out(&viewer, None)?;
        assert_eq!(send(&bare, Method::GET, url, &approved).await?.0, StatusCode::FORBIDDEN);
        server.stop.send_replace(true);
        Ok(())
    })
    .await
}
