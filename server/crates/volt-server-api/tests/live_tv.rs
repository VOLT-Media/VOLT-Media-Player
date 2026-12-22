mod support;
use anyhow::{Context, Result};
use axum::{
    body::{Body, to_bytes},
    extract::connect_info::MockConnectInfo,
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_core::{
    App, AppConfig,
    identity::{
        model::{CreateUserCommand, DeviceRegistration, SignInCommand},
        profile::{AgeGroup, PinChange},
    },
};
struct Tuner {
    url: String,
    stop: Arc<AtomicBool>,
    unavailable: Arc<AtomicBool>,
}
impl Drop for Tuner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
fn tuner(data: Vec<u8>) -> Result<Tuner> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let url = format!("http://{address}");
    let base = url.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let unavailable = Arc::new(AtomicBool::new(false));
    let failure = unavailable.clone();
    let data = Arc::new(data);
    std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut socket, _)) => {
                    let base = base.clone();
                    let stop = stopped.clone();
                    let data = data.clone();
                    let failure = failure.clone();
                    std::thread::spawn(move || {
                        let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
                        let mut request = [0; 8192];
                        let size = socket.read(&mut request).unwrap_or(0);
                        let text = String::from_utf8_lossy(&request[..size]);
                        if text.starts_with("GET /auto/v1 ") {
                            if failure.load(Ordering::Relaxed) {
                                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                return;
                            }
                            if socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nConnection: close\r\n\r\n").is_err(){return;}
                            while !stop.load(Ordering::Relaxed) {
                                for chunk in data.chunks(188 * 80) {
                                    if stop.load(Ordering::Relaxed)
                                        || socket.write_all(chunk).is_err()
                                    {
                                        return;
                                    }
                                    std::thread::sleep(Duration::from_millis(40));
                                }
                            }
                        } else {
                            let body = if text.starts_with("GET /discover.json ") {
                                json!({"FriendlyName":"Fixture tuner","TunerCount":2}).to_string()
                            } else if text.starts_with("GET /lineup.json ") {
                                json!([{"GuideNumber":"1","GuideName":"Volt Test Channel","URL":format!("{base}/auto/v1")},{"GuideNumber":"2","GuideName":"Protected","DRM":1,"URL":format!("{base}/auto/v2")}]).to_string()
                            } else if text.starts_with("GET /guide.xml ") {
                                let now = chrono::Utc::now();
                                let start = (now - chrono::Duration::minutes(10))
                                    .format("%Y%m%d%H%M%S +0000");
                                let end = (now + chrono::Duration::minutes(50))
                                    .format("%Y%m%d%H%M%S +0000");
                                let later = (now + chrono::Duration::hours(50))
                                    .format("%Y%m%d%H%M%S +0000");
                                let later_end = (now + chrono::Duration::hours(51))
                                    .format("%Y%m%d%H%M%S +0000");
                                format!(
                                    r#"<?xml version="1.0"?><!DOCTYPE tv SYSTEM "xmltv.dtd"><tv>
                                    <channel id="one"><display-name>1</display-name></channel>
                                    <programme channel="one" start="{start}" stop="{end}"><title>Fixture News</title><category>News</category><new/></programme>
                                    <programme channel="one" start="{later}" stop="{later_end}"><title>Weekend News</title></programme></tv>"#
                                )
                            } else {
                                return;
                            };
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = socket.write_all(response.as_bytes());
                        }
                    });
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
    Ok(Tuner {
        url,
        stop,
        unavailable,
    })
}
async fn gql(
    router: axum::Router,
    token: &str,
    client: &str,
    query: &str,
    variables: Value,
    tv: bool,
) -> Result<Value> {
    let mut request = Request::post("/graphql")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .header("x-volt-client", client);
    if tv {
        request = request.header("user-agent", "Mozilla/5.0 SMART-TV Tizen TV");
    }
    let response = router
        .oneshot(request.body(Body::from(
            json!({"query":query,"variables":variables}).to_string(),
        ))?)
        .await?;
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), 10 * 1024 * 1024).await?,
    )?)
}
#[tokio::test(flavor = "multi_thread")]
async fn dvr_records_tuner_packets_and_recovers_scheduled_work() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let sample = directory.path().join("sample.ts");
    let ffmpeg = std::env::var("VOLT_TEST_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
    generate_sample(&ffmpeg, &sample)?;
    let expected = std::fs::read(sample)?;
    let tuner = tuner(expected.clone())?;
    let config = AppConfig {
        database_path: directory.path().join("dvr.sqlite3"),
        search_data_dir: directory.path().join("search"),
        playback_hls_root_dir: directory.path().join("hls"),
        smg_base_url: None,
        ..Default::default()
    };
    let app = App::new(config.clone())?;
    let token = support::owner_access_token(&app, "owner")?;
    let owner = app.authenticate_access_token(&token, false)?;
    app.configure_live_tv(&owner, true, String::new())?;
    let settings = tokio::task::block_in_place(|| {
        app.add_live_tv_source(
            &owner,
            "DVR Fixture".into(),
            "hdhomerun".into(),
            tuner.url.clone(),
            Some(format!("{}/guide.xml", tuner.url)),
            false, 1,
        )
    })?;
    let src = settings["sources"][0]["id"].as_str().unwrap();
    let guide = app.live_tv_guide(&owner, true)?;
    let channel = guide["channels"][0]["id"].as_str().unwrap();
    // Open an independent server instance before the short wall-clock broadcast.
    // Schema checks on a cold Windows runner can outlast the broadcast itself.
    let restored = App::new(config.clone())?;
    let start = chrono::Utc::now().timestamp_millis() - 2_000;
    let mut programme = guide["channels"][0]["programs"][0].clone();
    programme["startsAt"] = json!(start);
    programme["endsAt"] = json!(start + 60_000);
    app.save_configuration_override(
        &owner,
        &format!("volt-live-tv-guide-{src}"),
        json!([programme]),
    )?;
    assert!(
        app.schedule_live_tv_recording(&owner, channel, start)
            .is_err()
    );
    app.configure_live_tv_dvr(&owner, directory.path().display().to_string(), 0, 0, 1)?;
    assert!(
        app.schedule_live_tv_recording(&owner, channel, start + 1)
            .is_err()
    );
    let discarded = app.schedule_live_tv_recording(&owner, channel, start)?;
    let cancelled = app.cancel_live_tv_recording(&owner, discarded["id"].as_str().unwrap())?;
    assert_eq!(cancelled["status"], "cancelled");
    let scheduled = app.schedule_live_tv_recording(&owner, channel, start)?;
    assert_eq!(
        scheduled,
        app.schedule_live_tv_recording(&owner, channel, start)?
    );
    let id = scheduled["id"].as_str().unwrap();
    drop(app);
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let tasks = restored.spawn_server_background_tasks(rx);
    let result = tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let jobs = restored.live_tv_recordings(&owner)?;
            let record = jobs
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"] == id)
                .unwrap();
            match record["status"].as_str() {
                Some("scheduled" | "recording") => {
                    tokio::time::sleep(Duration::from_millis(150)).await
                }
                Some("completed") => break Ok::<(), anyhow::Error>(()),
                _ => anyhow::bail!("unexpected recording status: {record}"),
            }
        }
    })
    .await;
    result??;
    let jobs = restored.live_tv_recordings(&owner)?;
    let record = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == id)
        .unwrap();
    let file = directory.path().join(record["fileName"].as_str().unwrap());
    assert!(record["fileName"].as_str().unwrap().starts_with("Fixture News - Volt Test Channel - "));
    let recorded = std::fs::read(&file)?;
    assert!(recorded.len() > 188 * 80);
    assert_eq!(recorded.len() % 188, 0);
    assert_eq!(&recorded[..188 * 80], &expected[..188 * 80]);
    assert!(!directory.path().join(format!("volt-{id}.part")).exists());
    // A finished recording plays through a normal session, even with its tuner off,
    // and is seekable from the start.
    let played = restored.start_live_tv(&owner, &format!("recording:{id}"))?;
    let session = played["id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let list = restored.live_tv_file(session, "index.m3u8", false)?;
            if std::fs::read_to_string(list).is_ok_and(|text| text.contains("#EXT-X-ENDLIST")) {
                break Ok::<(), anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await??;
    let first = restored.live_tv_file(session, "segment_000000.ts", false)?;
    assert!(std::fs::metadata(first)?.len() > 0);
    restored.stop_live_tv(&owner, session)?;
    assert!(restored.live_tv_file(session, "index.m3u8", false).is_err());
    restored.delete_live_tv_recording(&owner, id)?;
    assert!(!file.exists());
    assert!(restored.start_live_tv(&owner, &format!("recording:{id}")).is_err());

    let later = chrono::Utc::now().timestamp_millis();
    programme["startsAt"] = json!(later);
    programme["endsAt"] = json!(later + 30_000);
    restored.save_configuration_override(
        &owner,
        &format!("volt-live-tv-guide-{src}"),
        json!([programme]),
    )?;
    let active = restored.schedule_live_tv_recording(&owner, channel, later)?;
    let active_id = active["id"].as_str().unwrap();
    let partial = directory.path().join(format!("volt-{active_id}.part"));
    tokio::time::timeout(Duration::from_secs(8), async {
        while !partial.exists() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    restored.cancel_live_tv_recording(&owner, active_id)?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while partial.exists() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    assert!(
        restored
            .delete_live_tv_recording(&owner, active_id)
            .is_ok()
    );
    // Losing the signal pauses the recording; it continues when the tuner returns.
    let interrupted = restored.schedule_live_tv_recording(&owner, channel, later)?;
    let interrupted_id = interrupted["id"].as_str().unwrap();
    let partial = directory.path().join(format!("volt-{interrupted_id}.part"));
    tokio::time::timeout(Duration::from_secs(8), async {
        // Wait for picture data, not only the file: the signal is cut next.
        while std::fs::metadata(&partial).map_or(0, |file| file.len()) == 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    assert!(
        restored
            .delete_live_tv_recording(&owner, interrupted_id)
            .is_err()
    );
    tuner.unavailable.store(true, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(2)).await;
    tuner.unavailable.store(false, Ordering::Relaxed);
    shutdown.send_replace(true);
    tasks.wait().await;
    drop(restored);
    // The server stopped, but what was recorded is kept and continued.
    let before = std::fs::metadata(&partial)?.len();
    assert!(before > 0);
    let reopened = App::new(config)?;
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let tasks = reopened.spawn_server_background_tasks(rx);
    let record = tokio::time::timeout(Duration::from_secs(50), async {
        loop {
            let jobs = reopened.live_tv_recordings(&owner)?;
            let record = jobs
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"] == interrupted_id)
                .unwrap();
            match record["status"].as_str() {
                Some("completed") => return Ok::<_, anyhow::Error>(record.clone()),
                Some("scheduled" | "recording") => {
                    tokio::time::sleep(Duration::from_millis(100)).await
                }
                _ => anyhow::bail!("unexpected recording status: {record}"),
            }
        }
    })
    .await??;
    assert!(!partial.exists());
    assert!(record["message"].as_str().unwrap().contains("part is missing"));
    let kept = std::fs::metadata(directory.path().join(record["fileName"].as_str().unwrap()))?;
    assert!(kept.len() > before, "{} then {}", before, kept.len());
    assert_eq!(kept.len() % 188, 0);
    shutdown.send_replace(true);
    tasks.wait().await;
    Ok(())
}

fn generate_sample(ffmpeg: &str, fixture: &std::path::Path) -> Result<()> {
    let mut generator = std::process::Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        generator.creation_flags(0x08000000);
    }
    let generated = generator
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "20",
            "-c:v",
            "mpeg2video",
            "-b:v",
            "600k",
            "-c:a",
            "mp2",
            "-f",
            "mpegts",
        ])
        .arg(fixture)
        .status()?;
    assert!(generated.success());
    Ok(())
}
fn allow_loopback_addon_media(worker_root: &std::path::Path) -> Result<()> {
    use std::io::Write;

    let bridge = std::fs::read_dir(worker_root)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path().join("bridge.py")))
        .find(|path| path.is_file())
        .context("the add-on worker has not been unpacked")?;
    std::fs::OpenOptions::new()
        .append(true)
        .open(bridge)?
        .write_all(b"\n\ndef require_public_media_host(url):\n    pass\n")?;
    Ok(())
}
/// The server only accepts a configured tool path that exists, so look bare names up in PATH.
fn command_path(command: &str) -> Result<std::path::PathBuf> {
    let direct = std::path::PathBuf::from(command);
    if direct.exists() {
        return Ok(direct);
    }
    let file_name = format!("{command}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join(&file_name))
        .find(|path| path.is_file())
        .with_context(|| format!("{command} is not installed"))
}
#[tokio::test(flavor = "multi_thread")]
async fn live_tv_persistence_permissions_tuner_guide_and_playback() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let ffmpeg = std::env::var("VOLT_TEST_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
    let fixture = directory.path().join("fixture.ts");
    generate_sample(&ffmpeg, &fixture)?;
    let tuner = tuner(std::fs::read(fixture)?)?;
    let config = AppConfig {
        database_path: directory.path().join("volt.sqlite3"),
        search_data_dir: directory.path().join("search"),
        playback_hls_root_dir: directory.path().join("hls"),
        media_ffmpeg_path: Some(command_path(&ffmpeg)?),
        smg_base_url: None,
        ..AppConfig::default()
    };
    let app = Arc::new(App::new(config.clone())?);
    let token = support::owner_access_token(&app, "owner")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let client = support::approved_client_token(&app)?;
    let router = volt_server_api::build_router(app.clone())
        .layer(MockConnectInfo("127.0.0.1:58001".parse::<SocketAddr>()?));
    assert_eq!(app.live_tv_guide(&actor, true)?["enabled"], false);
    assert!(
        tokio::task::block_in_place(|| app.add_live_tv_source(
            &actor,
            "Tuner".into(),
            "hdhomerun".into(),
            tuner.url.clone(),
            None,
            false, 1,
        ))
        .is_err()
    );
    app.configure_live_tv(&actor, true, "pluto".into())?;
    let settings = tokio::task::block_in_place(|| {
        app.add_live_tv_source(
            &actor,
            "Fixture tuner".into(),
            "hdhomerun".into(),
            tuner.url.clone(),
            Some(format!("{}/guide.xml", tuner.url)),
            false, 1,
        )
    })?;
    assert_eq!(settings["sources"][0]["channelCount"], 1);
    let source_id = settings["sources"][0]["id"].as_str().unwrap();
    assert!(
        tokio::task::block_in_place(|| app.add_live_tv_source(
            &actor,
            "Duplicate".into(),
            "hdhomerun".into(),
            tuner.url.clone(),
            None,
            false, 1,
        ))
        .is_err()
    );
    let guide = app.live_tv_guide(&actor, true)?;
    assert_eq!(guide["channels"][0]["programs"][0]["title"], "Fixture News");
    assert_eq!(guide["channels"][0]["programs"][0]["category"], "News");
    assert_eq!(guide["channels"][0]["programs"][0]["isNew"], true);
    assert_eq!(guide["channels"][0]["programs"][1]["title"], "Weekend News");
    assert_eq!(guide["provider"]["name"], "Pluto TV");
    assert!(!guide.to_string().contains(&tuner.url));
    let restored = App::new(config.clone())?;
    assert_eq!(
        restored.live_tv_guide(&restored.system_actor(), true)?["channels"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let user = app.create_user(CreateUserCommand {
        username: "tvviewer".into(),
        display_name: "Viewer".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let signed = app.sign_in(SignInCommand {
        username: "tvviewer".into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: "livetv-test".into(),
            name: "TV Test".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    let viewer = app.authenticate_access_token(&signed.access_token, false)?;
    let kodi_settings = tokio::task::block_in_place(|| {
        app.add_live_tv_source(
            &actor,
            "Server Kodi".into(),
            "kodi".into(),
            String::new(),
            None,
            false, 1,
        )
    })?;
    let kodi_id = kodi_settings["sources"][1]["id"].as_str().unwrap();
    let registered = gql(
        router.clone(), &token, &client,
        "mutation($id:String!,$xml:String!){manageKodi(sourceId:$id,action:\"add\",value:$xml)}",
        json!({"id":kodi_id,"xml":r#"<addon id="repository.fixture" name="Local test" version="1"><extension point="xbmc.addon.repository"><dir><info>https://fixture.invalid/index</info><datadir>https://fixture.invalid/packages/</datadir></dir></extension></addon>"#}),
        false,
    ).await?;
    assert!(
        registered["data"]["manageKodi"]["repositories"]
            .as_array()
            .unwrap()
            .iter()
            .any(|repo| repo["id"] == "repository.fixture" && repo["enabled"] == true)
    );
    let menu = gql(
        router.clone(),
        &signed.access_token,
        &client,
        "query($id:String!){kodiMenu(sourceId:$id,folder:\"root\")}",
        json!({"id":kodi_id}),
        true,
    )
    .await?;
    assert_eq!(menu["data"]["kodiMenu"], json!([]), "{menu}");
    assert!(app.manage_kodi(&viewer, kodi_id, "refresh", "").is_err());
    assert!(app.kodi_menu(&viewer, kodi_id, "../manage").is_err());
    // Production playback refuses add-on media on private addresses, and this
    // test's tuner is on loopback. Lift that only in this test's own copy of the
    // worker; the refusal itself is covered by plugins/kodi/test_bridge.py.
    allow_loopback_addon_media(&config.database_path.with_extension("volt-plugins"))?;
    app.configure_live_tv(&actor, false, "pluto".into())?;
    app.configure_live_tv(&actor, true, "pluto".into())?;
    // Restore an installed Python package in this test's private catalogue. The
    // repository installer is exercised separately without a network dependency.
    let package = directory.path().join("fixture-plugin");
    std::fs::create_dir(&package)?;
    std::fs::write(
        package.join("addon.xml"),
        r#"<addon id="plugin.video.fixture" name="Fixture" version="1"><extension point="xbmc.python.pluginsource" library="video.py"><provides>video</provides></extension></addon>"#,
    )?;
    std::fs::write(
        package.join("video.py"),
        format!(
            r#"import sys, xbmcgui, xbmcplugin
if sys.argv[2] == '?unavailable':
    xbmcplugin.setResolvedUrl(1, False, xbmcgui.ListItem())
elif sys.argv[2]:
    xbmcplugin.setResolvedUrl(1, True, xbmcgui.ListItem(path="{}/auto/v1"))
else:
    for label, url in [("Sample", sys.argv[0]+"?unavailable"), ("*Sample", sys.argv[0]+"?play")]:
        item = xbmcgui.ListItem(label=label)
        item.setProperty("IsLive", "true")
        xbmcplugin.addDirectoryItem(1, url, item, False)
    xbmcplugin.endOfDirectory(1)
"#,
            tuner.url
        ),
    )?;
    let db = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(
            config
                .database_path
                .with_extension("volt-plugins")
                .join("catalogue.sqlite"),
        ),
    )
    .await?;
    sqlx::query("INSERT INTO installed(id,name,version,kind,path,visible) VALUES('plugin.video.fixture','Fixture','1','video',?,1)")
        .bind(package.to_string_lossy().as_ref())
        .execute(&db)
        .await?;
    db.close().await;
    let entries = tokio::task::block_in_place(|| app.kodi_menu(&viewer, kodi_id, "root"))?;
    let entry = tokio::task::block_in_place(|| {
        app.kodi_menu(&viewer, kodi_id, entries[0]["id"].as_str().unwrap())
    })?;
    assert_eq!(entry[0]["name"], "Sample");
    let cached_folder = format!("cached-{}", entries[0]["id"].as_str().unwrap());
    let cached = tokio::task::block_in_place(|| app.kodi_menu(&viewer, kodi_id, &cached_folder))?;
    assert_eq!(cached, entry);
    let live = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let live = tokio::task::block_in_place(|| app.kodi_menu(&viewer, kodi_id, "live"))?;
            if live.as_array().is_some_and(|rows| !rows.is_empty()) {
                return Ok::<_, anyhow::Error>(live);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    assert_eq!(live.as_array().unwrap().len(), 1);
    assert_eq!(live[0]["name"], "Sample");
    // Published add-ons also offer their first page as a home screen row.
    let home = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let home = tokio::task::block_in_place(|| app.kodi_menu(&viewer, kodi_id, "home"))?;
            if home.as_array().is_some_and(|rows| !rows.is_empty()) {
                return Ok::<_, anyhow::Error>(home);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    assert_eq!(home[0]["group"], "Fixture");
    assert_eq!(home[0]["name"], "Sample");
    assert_eq!(home[0]["groupId"], entries[0]["id"]);
    let selected = format!("kodi:{kodi_id}:{}", live[0]["id"].as_str().unwrap());
    let session = tokio::task::block_in_place(|| app.start_live_tv(&viewer, &selected))?;
    let manifest = router
        .clone()
        .oneshot(
            Request::get(session["streamUrl"].as_str().unwrap())
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(manifest.status(), StatusCode::OK);
    let body = to_bytes(manifest.into_body(), 100_000).await?;
    let segment = std::str::from_utf8(&body)?
        .lines()
        .find(|name| name.starts_with("segment_"))
        .unwrap();
    let stream_id = session["id"].as_str().unwrap();
    let response = router
        .clone()
        .oneshot(
            Request::get(format!("/media/live-tv/{stream_id}/{segment}"))
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let sample = directory.path().join("kodi-output.ts");
    std::fs::write(
        &sample,
        to_bytes(response.into_body(), 5 * 1024 * 1024).await?,
    )?;
    let decoded = std::process::Command::new(config.media_ffmpeg_path.as_ref().unwrap())
        .args(["-v", "error", "-i"])
        .arg(sample)
        .args(["-frames:v", "1", "-f", "framemd5", "pipe:1"])
        .output()?;
    assert!(decoded.status.success());
    assert!(
        String::from_utf8_lossy(&decoded.stdout)
            .lines()
            .any(|line| line.starts_with("0,"))
    );
    app.stop_live_tv(&viewer, session["id"].as_str().unwrap())?;
    app.remove_live_tv_source(&actor, kodi_id)?;
    assert!(app.kodi_menu(&viewer, kodi_id, "root").is_err());
    assert!(app.live_tv_settings(&viewer).is_err());
    assert!(app.configuration_override(&viewer, "volt-live-tv").is_err());
    assert!(
        app.configure_live_tv(&viewer, false, String::new())
            .is_err()
    );
    let tv_query = gql(
        router.clone(),
        &token,
        &client,
        "query{liveTv(guide:true)}",
        json!({}),
        true,
    )
    .await?;
    assert!(tv_query["errors"].is_null(), "{tv_query}");
    let tv_admin = gql(
        router.clone(),
        &token,
        &client,
        "query{liveTvSettings}",
        json!({}),
        true,
    )
    .await?;
    assert!(tv_admin["errors"].is_array(), "{tv_admin}");
    let id = guide["channels"][0]["id"].as_str().unwrap();
    // Simulate yesterday's cached URL. Starting playback must refresh only the
    // lineup, preserve its programme cache and use today's address.
    let section = format!("volt-live-tv-channels-{source_id}");
    let mut cached = app.configuration_override(&actor, &section)?.unwrap();
    cached[0]["url"] = json!(format!("{}/expired", tuner.url));
    app.save_configuration_override(&actor, &section, cached)?;
    let mut saved = app.configuration_override(&actor, "volt-live-tv")?.unwrap();
    saved["sources"][0]["refreshedAt"] = json!(0);
    app.save_configuration_override(&actor, "volt-live-tv", saved)?;
    let started = gql(
        router.clone(),
        &signed.access_token,
        &client,
        "mutation($id:String!){startLiveTv(channelId:$id)}",
        json!({"id":id}),
        false,
    )
    .await?;
    assert!(started["errors"].is_null(), "{started}");
    assert_eq!(
        app.configuration_override(&actor, &section)?.unwrap()[0]["url"],
        format!("{}/auto/v1", tuner.url)
    );
    assert_eq!(
        app.live_tv_guide(&viewer, true)?["channels"][0]["programs"][0]["title"],
        "Fixture News"
    );
    let viewer_refresh = gql(
        router.clone(),
        &signed.access_token,
        &client,
        "query{liveTv(guide:true,refresh:true)}",
        json!({}),
        false,
    )
    .await?;
    assert!(viewer_refresh["errors"].is_null(), "{viewer_refresh}");
    assert!(app.live_tv_settings(&viewer).is_err());
    let playing = &started["data"]["startLiveTv"];
    let stream_id = playing["id"].as_str().unwrap();
    let uri = playing["streamUrl"].as_str().unwrap();
    assert_eq!(
        router
            .clone()
            .oneshot(Request::get(uri).body(Body::empty())?)
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let playlist = router
        .clone()
        .oneshot(
            Request::get(uri)
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(playlist.status(), StatusCode::OK);
    let text = String::from_utf8(to_bytes(playlist.into_body(), 100000).await?.to_vec())?;
    assert!(
        text.contains("#EXTM3U") && text.contains("segment_"),
        "{text}"
    );
    assert!(!text.contains("#EXT-X-ENDLIST"));
    // Routine VOD cleanup used to classify the Live TV namespace as orphaned
    // and erase the playing channel's buffer on the next background tick.
    let orphan = config.playback_hls_root_dir.join("abandoned-vod");
    std::fs::create_dir_all(&orphan)?;
    std::fs::write(orphan.join("unused.ts"), b"stale")?;
    for _ in 0..3 {
        app.cleanup_playback_runtime(&actor)?;
        assert!(
            config
                .playback_hls_root_dir
                .join("live-tv")
                .join(stream_id)
                .join("index.m3u8")
                .is_file(),
            "cleanup erased an active Live TV buffer"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        !orphan.exists(),
        "abandoned VOD buffers should still be cleaned"
    );
    assert!(
        app.reset_playback_hls_workdir(&actor).is_err(),
        "a manual reset must not erase an active tuner stream"
    );
    let segment = text
        .lines()
        .find(|line| line.starts_with("segment_"))
        .unwrap();
    let segment_uri = format!("/media/live-tv/{stream_id}/{segment}");
    let bytes = router
        .clone()
        .oneshot(
            Request::get(&segment_uri)
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bytes.status(), StatusCode::OK);
    assert!(
        !to_bytes(bytes.into_body(), 5 * 1024 * 1024)
            .await?
            .is_empty()
    );
    let forbidden = app.stop_live_tv(&actor, stream_id);
    assert!(forbidden.is_err());
    // A removed upstream channel must produce an immediate, useful failure,
    // rather than keeping the client in a 60-second startup loop.
    tuner.unavailable.store(true, Ordering::Relaxed);
    let failed = gql(
        router.clone(),
        &signed.access_token,
        &client,
        "mutation($id:String!){startLiveTv(channelId:$id)}",
        json!({"id":id}),
        false,
    )
    .await?;
    assert!(failed["errors"].is_null(), "{failed}");
    let failed_uri = failed["data"]["startLiveTv"]["streamUrl"].as_str().unwrap();
    let failure_start = Instant::now();
    let response = router
        .clone()
        .oneshot(
            Request::get(failed_uri)
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(failure_start.elapsed() < Duration::from_secs(5));
    let failure_body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 10000).await?)?;
    assert!(
        failure_body["error"]
            .as_str()
            .unwrap()
            .contains("no longer available")
    );
    assert!(!failure_body.to_string().contains(&tuner.url));
    app.set_account_profile_with_action(
        &app.system_action_context(),
        &app.system_actor(),
        user.id,
        AgeGroup::Kid,
        PinChange::Keep,
    )?;
    assert_eq!(app.live_tv_guide(&viewer, true)?["enabled"], false);
    assert!(app.start_live_tv(&viewer, id).is_err());
    assert_eq!(
        router
            .clone()
            .oneshot(
                Request::get(failed_uri)
                    .header("x-volt-client", &client)
                    .body(Body::empty())?
            )
            .await?
            .status(),
        StatusCode::NOT_FOUND,
        "profile revocation must take precedence over a retained upstream error"
    );
    assert_eq!(
        router
            .clone()
            .oneshot(
                Request::get(&segment_uri)
                    .header("x-volt-client", &client)
                    .body(Body::empty())?
            )
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    app.configure_live_tv(&actor, false, String::new())?;
    assert_eq!(app.live_tv_guide(&actor, true)?["enabled"], false);
    let kept = app.live_tv_settings(&actor)?;
    assert_eq!(kept["sources"].as_array().unwrap().len(), 1);
    app.remove_live_tv_source(&actor, source_id)?;
    assert!(
        app.live_tv_settings(&actor)?["sources"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let began = Instant::now();
    while config
        .playback_hls_root_dir
        .join("live-tv")
        .join(stream_id)
        .exists()
        && began.elapsed() < Duration::from_secs(10)
    {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        !config
            .playback_hls_root_dir
            .join("live-tv")
            .join(stream_id)
            .exists(),
        "stream must release its worker and remove its buffer"
    );
    Ok(())
}
