//! Casting to a (simulated) Chromecast and controlling another Volt app, against a
//! real server on a real socket.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use async_graphql::futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::{RouterOptions, build_router_with};
use volt_server_core::casting::simulator::{Simulator, Snapshot};
use volt_server_core::casting::{CastDevice, CastSettings};
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

const EPISODE_MS: i64 = 600_000;

struct Home {
    app: Arc<App>,
    tv: Simulator,
    address: SocketAddr,
    /// An approved Volt client.
    http: reqwest::Client,
    /// A device that knows nothing but an address.
    stranger: reqwest::Client,
    phone: String,
    television: String,
    episodes: Vec<String>,
    _files: tempfile::TempDir,
}

impl Home {
    async fn new(speed: f64) -> Result<Self> {
        let files = tempfile::tempdir()?;
        let app = Arc::new(App::new(AppConfig {
            search_enabled: false,
            datastore_url: None,
            smg_base_url: None,
            search_data_dir: files.path().join("search"),
            database_path: files.path().join("volt.sqlite3"),
            playback_hls_root_dir: files.path().join("hls"),
            subtitle_artifacts_dir: files.path().join("subtitles"),
            trickplay_artifacts_dir: files.path().join("trickplay"),
            ..AppConfig::default()
        })?);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let episodes = add_series(&app, files.path()).await?;
        let tv = Simulator::start(([127, 0, 0, 1], 0).into(), speed).await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let router = build_router_with(
            app.clone(),
            RouterOptions {
                cast: CastSettings {
                    devices: vec![CastDevice {
                        id: "living-room".into(),
                        name: "Living Room".into(),
                        model: "Chromecast".into(),
                        address: tv.address,
                    }],
                    ..CastSettings::default()
                },
                listen: Some(address),
            },
        );
        tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
        });
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-volt-client", support::approved_client_token(&app)?.parse()?);
        Ok(Self {
            phone: sign_in(&app, "phone")?,
            television: sign_in(&app, "tv")?,
            app,
            tv,
            address,
            http: reqwest::Client::builder()
                .no_proxy()
                .default_headers(headers)
                .build()?,
            stranger: reqwest::Client::builder().no_proxy().build()?,
            episodes,
            _files: files,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> Result<(u16, Value)> {
        let response = self
            .http
            .post(self.url(path))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await?;
        let status = response.status().as_u16();
        Ok((status, response.json().await.unwrap_or_default()))
    }

    async fn cast(&self, episode: usize) -> Result<(u16, Value)> {
        let body = json!({ "playableRef": self.episodes[episode], "positionMs": 0 });
        self.post(&self.phone, "/api/volt/remote/targets/cast-living-room/play", body)
            .await
    }

    async fn command(&self, body: Value) -> Result<()> {
        let path = "/api/volt/remote/targets/cast-living-room/command";
        let (status, answer) = self.post(&self.phone, path, body).await?;
        anyhow::ensure!(status == 204, "{status} {answer}");
        Ok(())
    }

    async fn targets(&self, token: &str) -> Result<Vec<Value>> {
        let response = self
            .http
            .get(self.url("/api/volt/remote/targets"))
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?;
        let body: Value = response.json().await?;
        Ok(body["targets"].as_array().cloned().unwrap_or_default())
    }

    async fn cast_target(&self) -> Result<Value> {
        self.targets(&self.phone)
            .await?
            .into_iter()
            .find(|target| target["id"] == "cast-living-room")
            .context("the Chromecast is listed")
    }

    async fn until_tv(&self, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
        for _ in 0..200 {
            let now = self.tv.snapshot();
            if wanted(&now) {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the TV never got there: {:?}", self.tv.snapshot());
    }

    async fn bookmark_ms(&self, episode: usize) -> Result<Option<i64>> {
        let id = self.episodes[episode].trim_start_matches("episode:");
        let pool = self.app.datastore().sqlite_services().unwrap().pool().clone();
        Ok(
            sqlx::query_scalar("select position_ms from playback_bookmarks where item_id = ?")
                .bind(id)
                .fetch_optional(&pool)
                .await?,
        )
    }

    async fn socket(&self, token: &str) -> Result<Socket> {
        let mut request = format!("ws://{}/socket", self.address).into_client_request()?;
        request
            .headers_mut()
            .insert("authorization", format!("Bearer {token}").parse()?);
        let (stream, _) = tokio_tungstenite::connect_async(request).await?;
        Ok(Socket(stream))
    }
}

struct Socket(
    tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
);

impl Socket {
    async fn send(&mut self, kind: &str, data: Value) -> Result<()> {
        let message = json!({ "MessageType": kind, "Data": data }).to_string();
        self.0.send(Message::Text(message.into())).await?;
        Ok(())
    }

    /// The next message of `kind` for which `wanted` holds.
    async fn next(&mut self, kind: &str, wanted: impl Fn(&Value) -> bool) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let message = self.0.next().await.context("socket closed")??;
                let Message::Text(text) = message else {
                    continue;
                };
                let value: Value = serde_json::from_str(&text)?;
                if value["MessageType"] == kind && wanted(&value["Data"]) {
                    return Ok(value["Data"].clone());
                }
            }
        })
        .await
        .with_context(|| format!("no {kind}"))?
    }
}

fn sign_in(app: &App, device: &str) -> Result<String> {
    Ok(app
        .sign_in(SignInCommand {
            username: "owner".into(),
            password: "secret-password".into(),
            device: DeviceRegistration {
                client_device_id: device.into(),
                name: device.into(),
                platform: "web".into(),
            },
            request_is_remote: false,
        })?
        .access_token)
}

/// A series with two episodes a Chromecast plays as they are.
async fn add_series(app: &App, root: &std::path::Path) -> Result<Vec<String>> {
    let folder = root.join("shows");
    std::fs::create_dir_all(&folder)?;
    let library = app.add_library_root(
        &app.system_actor(),
        AddLibraryRoot {
            name: "Shows".into(),
            path: folder.display().to_string(),
            collection_type: None,
        },
    )?;
    let library = library.id.to_string();
    let details: MediaSourceTechnicalDetails = serde_json::from_value(json!({
        "duration_ms": EPISODE_MS, "container": "mp4",
        "video_codec": "h264", "video_profile": "high", "video_level": "40",
        "video_bit_depth": 8, "video_chroma_subsampling": "4:2:0",
        "width": 1920, "height": 1080, "frame_rate": 24.0, "bitrate_bps": 4_000_000,
        "audio_tracks": [{
            "stream_index": 1, "codec": "aac", "language": "eng", "channels": 2,
            "bitrate_bps": 128_000, "sample_rate_hz": 48_000, "channel_layout": "stereo",
            "is_default": true,
        }],
        "subtitle_tracks": [],
    }))?;
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    let (series, season) = (uuid(), uuid());
    sqlx::query(
        "insert into series (series_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
         values (?, ?, 'Severance', 1, 1, 1)",
    )
    .bind(&series)
    .bind(&library)
    .execute(&pool)
    .await?;
    sqlx::query(
        "insert into seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms)
         values (?, ?, 1, 'Season 1', 1, 1)",
    )
    .bind(&season)
    .bind(&series)
    .execute(&pool)
    .await?;
    let mut episodes = Vec::new();
    for (number, title) in [(1, "Good News About Hell"), (2, "Half Loop")] {
        let episode = uuid();
        let path = folder.join(format!("s01e0{number}.mp4"));
        std::fs::write(&path, vec![number as u8; 4096])?;
        sqlx::query(
            "insert into episodes (episode_id, series_id, season_id, title, episode_number, metadata_complete, created_at_ms, updated_at_ms)
             values (?, ?, ?, ?, ?, 1, 1, 1)",
        )
        .bind(&episode)
        .bind(&series)
        .bind(&season)
        .bind(title)
        .bind(number)
        .execute(&pool)
        .await?;
        sqlx::query(
            "insert into media_sources (
                media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                source_signature_value, file_signature, availability_status, probe_status,
                technical_details_json, duration_ms, container, video_codec, video_profile,
                video_level, video_bit_depth, video_chroma_subsampling, width, height, frame_rate,
                bitrate_bps, audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms,
                last_seen_at_ms
            ) values (?, ?, 'episode', ?, ?, ?, ?, 4096, 1, 'test', ?, ?, 'available', 'ready',
                ?, ?, 'mp4', 'h264', 'high', '40', 8, '4:2:0', 1920, 1080, 24.0, 4000000, ?, '[]', 1, 1, 1)",
        )
        .bind(uuid())
        .bind(&library)
        .bind(&episode)
        .bind(path.display().to_string())
        .bind(format!("s01e0{number}.mp4"))
        .bind(title)
        .bind(title)
        .bind(title)
        .bind(serde_json::to_string(&details)?)
        .bind(EPISODE_MS)
        .bind(serde_json::to_string(&details.audio_tracks)?)
        .execute(&pool)
        .await?;
        episodes.push(format!("episode:{episode}"));
    }
    Ok(episodes)
}

fn uuid() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn casts_controls_and_saves_progress() -> Result<()> {
    let home = Home::new(1.0).await?;
    assert_eq!(home.cast_target().await?["playing"], Value::Null);
    let (status, body) = home.cast(0).await?;
    assert_eq!(status, 204, "{body}");

    let tv = home.until_tv(|tv| tv.player_state == "PLAYING").await;
    let media = &tv.loads[0]["media"];
    assert_eq!(media["metadata"]["title"], "Severance");
    assert_eq!(
        media["metadata"]["subtitle"],
        "Episode 1 · Good News About Hell"
    );
    let url = media["contentUrl"].as_str().unwrap();
    assert!(url.contains("/media/receivers/"), "{url}");
    assert!(tv.fetches.iter().all(|fetch| fetch.readable), "{tv:?}");

    home.command(json!({ "command": "seek", "positionMs": 120_000 }))
        .await?;
    home.command(json!({ "command": "pause" })).await?;
    home.until_tv(|tv| tv.player_state == "PAUSED" && tv.position_ms >= 120_000)
        .await;
    home.command(json!({ "command": "volume", "level": 0.3 })).await?;
    home.until_tv(|tv| (tv.volume - 0.3).abs() < 0.001).await;
    let target = home.cast_target().await?;
    assert_eq!(target["playing"]["title"], "Severance");
    assert_eq!(target["playing"]["hasNext"], true);

    // Someone else in the house sees that it is taken, not what is on.
    home.command(json!({ "command": "stop" })).await?;
    home.until_tv(|tv| !tv.running).await;
    let stream = reqwest::Url::parse(url)?;
    for _ in 0..100 {
        if home.cast_target().await?["playing"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let saved = home.bookmark_ms(0).await?.context("the position is saved")?;
    assert!((120_000..125_000).contains(&saved), "{saved}");
    // The address the TV had is worthless afterwards.
    let after = home.stranger.get(stream).send().await?;
    assert!(!after.status().is_success(), "{}", after.status());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_episode_follows() -> Result<()> {
    // Ten minutes in three seconds.
    let home = Home::new(200.0).await?;
    assert_eq!(home.cast(0).await?.0, 204);
    let tv = home.until_tv(|tv| tv.loads.len() == 2).await;
    assert_eq!(
        tv.loads[1]["media"]["metadata"]["subtitle"],
        "Episode 2 · Half Loop"
    );
    // After the last one the TV goes back to its home screen.
    home.until_tv(|tv| !tv.running).await;
    assert_eq!(home.tv.snapshot().loads.len(), 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_or_ending_the_stream_stops_the_tv() -> Result<()> {
    let home = Home::new(1.0).await?;
    assert_eq!(home.cast(0).await?.0, 204);
    home.until_tv(|tv| tv.player_state == "PLAYING").await;
    let actor = home.app.authenticate_access_token(&home.phone, false)?;
    home.app.sign_out(&actor, None)?;
    let stream = home.tv.snapshot().loads[0]["media"]["contentUrl"]
        .as_str()
        .unwrap()
        .to_string();
    // The stream is refused at once; the TV itself stops after two missed reports.
    assert_eq!(home.stranger.get(stream).send().await?.status().as_u16(), 404);
    for _ in 0..30 {
        if !home.tv.snapshot().running {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("the TV kept playing");
}

#[tokio::test(flavor = "multi_thread")]
async fn receiver_addresses_only_work_for_receivers() -> Result<()> {
    let home = Home::new(1.0).await?;
    // A lease started by a normal browser is not reachable without its sign-in.
    let query = "mutation($input: StartPlaybackForPlayableInputType!) {
        startPlaybackForPlayable(input: $input) { delivery { fileUrl } } }";
    for (air_play, prefix, answer) in [
        (false, "/media/leases/", 404),
        (true, "/media/receivers/", 200),
    ] {
        let (_, body) = home
            .post(
                &home.phone,
                "/graphql",
                json!({ "query": query, "variables": { "input": {
                    "playableRef": home.episodes[0],
                    "playbackProfile": {
                        "browserFamily": "safari",
                        "supportedDirectPlayContainers": ["mp4"],
                        "supportedVideoCodecs": [{ "codec": "h264", "profiles": ["high"], "maxLevel": "5.1" }],
                        "supportedAudioCodecs": [{ "codec": "aac", "maxChannels": 2 }],
                        "supportsAirPlay": air_play,
                        "supportsTextSubtitles": true,
                        "supportsImageSubtitles": false,
                        "supportsHdr": false,
                        "supportsDolbyVision": false,
                        "supportsHlsFmp4": true,
                    },
                } } }),
            )
            .await?;
        let url = body["data"]["startPlaybackForPlayable"]["delivery"]["fileUrl"]
            .as_str()
            .with_context(|| body.to_string())?
            .to_string();
        assert!(url.starts_with(prefix), "{url}");
        let receiver = url.replace("/media/leases/", "/media/receivers/");
        let response = home
            .stranger
            .get(home.url(&receiver))
            .header("origin", "https://www.gstatic.com")
            .send()
            .await?;
        assert_eq!(response.status().as_u16(), answer);
        assert_eq!(response.headers()["access-control-allow-origin"], "*");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_controls_the_tv_app() -> Result<()> {
    let home = Home::new(1.0).await?;
    let mut tv = home.socket(&home.television).await?;
    let mut phone = home.socket(&home.phone).await?;
    phone.send("VoltRemoteWatch", json!({})).await?;
    tv.send("VoltPlayerState", json!({ "kind": "tv", "name": "Bedroom TV" }))
        .await?;
    let seen = phone
        .next("VoltRemoteTargets", |data| {
            data.to_string().contains("Bedroom TV")
        })
        .await?;
    let id = seen["targets"][0]["id"].as_str().unwrap().to_string();
    // An app never offers itself.
    assert_eq!(home.targets(&home.television).await?.len(), 1);

    let play = json!({ "playableRef": home.episodes[1], "positionMs": 5_000, "subtitle": 3 });
    let path = format!("/api/volt/remote/targets/{id}");
    let (status, body) = home.post(&home.phone, &format!("{path}/play"), play).await?;
    assert_eq!(status, 204, "{body}");
    let message = tv.next("Play", |_| true).await?;
    assert_eq!(message["VoltPlayableRef"], home.episodes[1]);
    assert_eq!(message["StartPositionTicks"], 50_000_000);
    assert_eq!(message["SubtitleStreamIndex"], 3);

    tv.send(
        "VoltPlayerState",
        json!({ "kind": "tv", "name": "Bedroom TV", "volume": 0.5, "playing": {
            "itemId": "x", "playableRef": home.episodes[1], "title": "Half Loop",
            "positionMs": 5_000, "durationMs": EPISODE_MS,
        }}),
    )
    .await?;
    phone
        .next("VoltRemoteTargets", |data| {
            data["targets"][0]["playing"]["title"] == "Half Loop"
        })
        .await?;

    let command = format!("{path}/command");
    home.post(&home.phone, &command, json!({ "command": "press", "key": "up" }))
        .await?;
    let press = tv.next("GeneralCommand", |_| true).await?;
    assert_eq!(press["Name"], "MoveUp");
    let bad = json!({ "command": "format" });
    assert_eq!(home.post(&home.phone, &command, bad).await?.0, 422);

    // Jellyfin's own remote-control routes reach the same app.
    let sessions: Value = home
        .http
        .get(home.url("/Sessions"))
        .bearer_auth(&home.phone)
        .send()
        .await?
        .json()
        .await?;
    let session = id.trim_start_matches("app-");
    let listed = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["Id"] == session)
        .context("the TV is in /Sessions")?;
    assert_eq!(listed["NowPlayingItem"]["Name"], "Half Loop");
    assert_eq!(listed["PlayState"]["VolumeLevel"], 50);
    let message = json!({ "Header": "Kitchen", "Text": "Dinner!", "TimeoutMs": 5000 });
    let route = format!("/Sessions/{session}/Message");
    assert_eq!(home.post(&home.phone, &route, message).await?.0, 204);
    let shown = tv.next("GeneralCommand", |_| true).await?;
    assert_eq!(shown["Arguments"]["Text"], "Dinner!");
    let route = format!("/Sessions/{session}/Playing/Stop");
    assert_eq!(home.post(&home.phone, &route, json!({})).await?.0, 204);
    assert_eq!(tv.next("Playstate", |_| true).await?["Command"], "Stop");

    // Closing the app takes it off the list.
    drop(tv);
    phone
        .next("VoltRemoteTargets", |data| {
            !data.to_string().contains("Bedroom TV")
        })
        .await?;
    assert_eq!(home.post(&home.phone, &command, json!({ "command": "play" })).await?.0, 404);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn other_people_stay_out() -> Result<()> {
    let home = Home::new(1.0).await?;
    home.app.create_user(
        volt_server_core::identity::model::CreateUserCommand {
            username: "guest".into(),
            display_name: "Guest".into(),
            password: "guest-password".into(),
            role: AssignableRole::User,
        },
    )?;
    let guest = home
        .app
        .sign_in(SignInCommand {
            username: "guest".into(),
            password: "guest-password".into(),
            device: DeviceRegistration {
                client_device_id: "guest".into(),
                name: "Guest phone".into(),
                platform: "web".into(),
            },
            request_is_remote: false,
        })?
        .access_token;
    let mut tv = home.socket(&home.television).await?;
    tv.send("VoltPlayerState", json!({ "kind": "tv", "name": "Bedroom TV" }))
        .await?;
    assert_eq!(home.cast(0).await?.0, 204);
    home.until_tv(|tv| tv.player_state == "PLAYING").await;

    let seen = home.targets(&guest).await?;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["busyWith"], "Owner");
    assert_eq!(seen[0]["playing"], Value::Null);
    let path = "/api/volt/remote/targets/cast-living-room/command";
    let (status, _) = home.post(&guest, path, json!({ "command": "stop" })).await?;
    assert_eq!(status, 409);
    assert_eq!(home.tv.snapshot().player_state, "PLAYING");
    let unsigned = home.http.get(home.url("/api/volt/remote/targets")).send().await?;
    assert_eq!(unsigned.status().as_u16(), 401);
    Ok(())
}
