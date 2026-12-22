//! A Chromecast made of software, for tests and for development without a device.
//!
//! It speaks the same protocol over TLS and really fetches what it is told to play,
//! the way the receiver page on a Chromecast does: from another origin and without
//! signing in. It doesn't decode video. `examples/cast_simulator.rs` runs it on its
//! own.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, broadcast, mpsc};
use tokio::time::{Instant, sleep};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;

use super::protocol::{
    CastMessage, NS_CONNECTION, NS_HEARTBEAT, NS_MEDIA, NS_RECEIVER, read_message, write_message,
};

const PLATFORM: &str = "receiver-0";
const APP: &str = "CC1AD845";
const RECEIVER_ORIGIN: &str = "https://www.gstatic.com";
/// Segments fetched from a playlist; enough to know that it plays.
const SEGMENTS_TO_FETCH: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    pub url: String,
    pub status: u16,
    /// `Access-Control-Allow-Origin` allows the receiver page to read it.
    pub readable: bool,
    pub body: String,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub running: bool,
    pub player_state: String,
    pub position_ms: u64,
    pub loads: Vec<Value>,
    pub fetches: Vec<Fetch>,
    pub volume: f64,
    pub muted: bool,
}

struct State {
    app: Option<u32>,
    launches: u32,
    media: Option<Media>,
    next_media: i64,
    volume: f64,
    muted: bool,
    loads: Vec<Value>,
    fetches: Vec<Fetch>,
}

struct Media {
    session: i64,
    item: Value,
    duration: f64,
    state: &'static str,
    base: f64,
    since: Instant,
}

pub struct Simulator {
    pub address: SocketAddr,
    shared: Arc<Shared>,
    server: tokio::task::JoinHandle<()>,
}

struct Shared {
    state: Mutex<State>,
    /// Status messages for every connected sender.
    events: broadcast::Sender<(String, &'static str, Value)>,
    cut: Notify,
    /// How many times faster than real time titles play.
    speed: f64,
    http: reqwest::Client,
}

impl Drop for Simulator {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Simulator {
    pub async fn start(bind: SocketAddr, speed: f64) -> Result<Self> {
        let certificate = rcgen::generate_simple_self_signed(vec!["chromecast".into()])?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let key = rustls::pki_types::PrivateKeyDer::try_from(certificate.key_pair.serialize_der())
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![certificate.cert.der().clone()], key)?;
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind(bind).await?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                app: None,
                launches: 0,
                media: None,
                next_media: 1,
                volume: 0.5,
                muted: false,
                loads: Vec::new(),
                fetches: Vec::new(),
            }),
            events: broadcast::channel(64).0,
            cut: Notify::new(),
            speed,
            http: reqwest::Client::builder().no_proxy().build()?,
        });
        let device = shared.clone();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let device = device.clone();
                tokio::spawn(async move {
                    let _ = device.serve(acceptor, stream).await;
                });
            }
        });
        Ok(Self {
            address,
            shared,
            server,
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.shared.state.lock();
        Snapshot {
            running: state.app.is_some(),
            player_state: state
                .media
                .as_ref()
                .map(|media| media.state)
                .unwrap_or("IDLE")
                .into(),
            position_ms: state
                .media
                .as_ref()
                .map(|media| (media.position(self.shared.speed) * 1000.0) as u64)
                .unwrap_or_default(),
            loads: state.loads.clone(),
            fetches: state.fetches.clone(),
            volume: state.volume,
            muted: state.muted,
        }
    }

    /// Someone presses Home on the TV's own remote.
    pub fn close_app(&self) {
        self.shared.stop_app();
    }

    /// The network drops every connection; the TV keeps playing.
    pub fn cut_connections(&self) {
        self.shared.cut.notify_waiters();
    }

    /// Someone presses Pause on the TV's own remote.
    pub fn pause(&self) {
        self.shared.set_player("PAUSED", None);
        self.shared.broadcast_media(0);
    }
}

impl Media {
    fn position(&self, speed: f64) -> f64 {
        if self.state == "PLAYING" {
            (self.base + self.since.elapsed().as_secs_f64() * speed).min(self.duration)
        } else {
            self.base
        }
    }
}

impl Shared {
    async fn serve(self: Arc<Self>, acceptor: TlsAcceptor, stream: TcpStream) -> Result<()> {
        let (mut reader, mut writer) = tokio::io::split(acceptor.accept(stream).await?);
        let mut events = self.events.subscribe();
        let (direct, mut replies) = mpsc::unbounded_channel::<CastMessage>();
        let writing = tokio::spawn(async move {
            loop {
                let message = tokio::select! {
                    Some(reply) = replies.recv() => reply,
                    Ok((source, namespace, payload)) = events.recv() => {
                        CastMessage::json(&source, "*", namespace, &payload)
                    }
                    else => return,
                };
                if write_message(&mut writer, &message).await.is_err() {
                    return;
                }
            }
        });
        let cut = self.cut.notified();
        tokio::pin!(cut);
        loop {
            let message = tokio::select! {
                message = read_message(&mut reader) => match message {
                    Ok(message) => message,
                    Err(_) => break,
                },
                _ = &mut cut => break,
            };
            let payload = message.value();
            let request = payload["requestId"].as_u64().unwrap_or_default();
            match (message.namespace.as_str(), payload["type"].as_str()) {
                (NS_HEARTBEAT, Some("PING")) => {
                    let pong = json!({ "type": "PONG" });
                    direct.send(CastMessage::json(PLATFORM, &message.source, NS_HEARTBEAT, &pong))?;
                }
                (NS_RECEIVER, Some(kind)) => self.receiver_command(kind, request, &payload),
                (NS_MEDIA, Some(kind)) => {
                    if self.transport().as_deref() == Some(message.destination.as_str()) {
                        self.clone().media_command(kind, request, &payload);
                    }
                }
                (NS_CONNECTION, _) => {}
                _ => {}
            }
        }
        writing.abort();
        Ok(())
    }

    fn transport(&self) -> Option<String> {
        self.state.lock().app.map(|launch| format!("web-{launch}"))
    }

    fn receiver_command(&self, kind: &str, request: u64, payload: &Value) {
        match kind {
            "LAUNCH" => {
                let mut state = self.state.lock();
                if state.app.is_none() && payload["appId"] == APP {
                    state.launches += 1;
                    state.app = Some(state.launches);
                }
            }
            "STOP" => {
                self.stop_app();
            }
            "SET_VOLUME" => {
                let mut state = self.state.lock();
                if let Some(level) = payload["volume"]["level"].as_f64() {
                    state.volume = level;
                }
                if let Some(muted) = payload["volume"]["muted"].as_bool() {
                    state.muted = muted;
                }
            }
            _ => {}
        }
        self.broadcast_receiver(request);
    }

    fn stop_app(&self) {
        {
            let mut state = self.state.lock();
            state.app = None;
            state.media = None;
        }
        self.broadcast_receiver(0);
    }

    fn broadcast_receiver(&self, request: u64) {
        let state = self.state.lock();
        let mut status = json!({ "volume": { "level": state.volume, "muted": state.muted } });
        if let Some(launch) = state.app {
            status["applications"] = json!([{
                "appId": APP,
                "displayName": "Default Media Receiver",
                "sessionId": format!("session-{launch}"),
                "transportId": format!("web-{launch}"),
            }]);
        }
        let payload = json!({ "type": "RECEIVER_STATUS", "requestId": request, "status": status });
        let _ = self.events.send((PLATFORM.into(), NS_RECEIVER, payload));
    }

    fn media_command(self: Arc<Self>, kind: &str, request: u64, payload: &Value) {
        match kind {
            "LOAD" => {
                self.state.lock().loads.push(payload.clone());
                let load = payload.clone();
                tokio::spawn(async move { self.load(request, load).await });
                return;
            }
            "PLAY" => self.set_player("PLAYING", None),
            "PAUSE" => self.set_player("PAUSED", None),
            "SEEK" => {
                let state = match payload["resumeState"].as_str() {
                    Some("PLAYBACK_PAUSE") => Some("PAUSED"),
                    _ => None,
                };
                let current = self.state.lock().media.as_ref().map(|media| media.state);
                if let Some(state) = state.or(current) {
                    self.set_player(state, payload["currentTime"].as_f64());
                }
            }
            _ => {}
        }
        self.broadcast_media(request);
    }

    fn set_player(&self, player: &'static str, position: Option<f64>) {
        let mut state = self.state.lock();
        if let Some(media) = &mut state.media {
            media.base = position
                .unwrap_or_else(|| media.position(self.speed))
                .min(media.duration);
            media.since = Instant::now();
            media.state = player;
        }
    }

    fn broadcast_media(&self, request: u64) {
        let Some(transport) = self.transport() else {
            return;
        };
        let state = self.state.lock();
        let status = state.media.as_ref().map(|media| {
            json!({
                "mediaSessionId": media.session,
                "playerState": media.state,
                "currentTime": media.position(self.speed),
                "media": media.item,
            })
        });
        let payload = json!({
            "type": "MEDIA_STATUS",
            "requestId": request,
            "status": status.into_iter().collect::<Vec<_>>(),
        });
        let _ = self.events.send((transport, NS_MEDIA, payload));
    }

    async fn load(self: Arc<Self>, request: u64, load: Value) {
        let item = load["media"].clone();
        let Some(transport) = self.transport() else {
            return;
        };
        let duration = match self.fetch_title(&item).await {
            Ok(duration) => duration,
            Err(error) => {
                tracing::warn!(%error, "simulated chromecast can't play the title");
                let payload = json!({ "type": "LOAD_FAILED", "requestId": request });
                let _ = self.events.send((transport, NS_MEDIA, payload));
                return;
            }
        };
        let mut item = item;
        item["duration"] = json!(duration);
        let session = {
            let mut state = self.state.lock();
            let session = state.next_media;
            state.next_media += 1;
            state.media = Some(Media {
                session,
                item,
                duration,
                state: "PLAYING",
                base: load["currentTime"].as_f64().unwrap_or_default(),
                since: Instant::now(),
            });
            session
        };
        self.broadcast_media(request);
        self.play_to_end(session).await;
    }

    async fn play_to_end(&self, session: i64) {
        loop {
            sleep(Duration::from_millis(50)).await;
            {
                let state = self.state.lock();
                match &state.media {
                    Some(media) if media.session == session => {
                        if media.position(self.speed) < media.duration {
                            continue;
                        }
                    }
                    _ => return,
                }
            }
            let Some(transport) = self.transport() else {
                return;
            };
            self.state.lock().media = None;
            let payload = json!({
                "type": "MEDIA_STATUS",
                "requestId": 0,
                "status": [{
                    "mediaSessionId": session,
                    "playerState": "IDLE",
                    "idleReason": "FINISHED",
                    "currentTime": 0,
                }],
            });
            let _ = self.events.send((transport, NS_MEDIA, payload));
            return;
        }
    }

    async fn fetch_title(&self, item: &Value) -> Result<f64> {
        let url = item["contentUrl"].as_str().context("no address")?;
        for track in item["tracks"].as_array().into_iter().flatten() {
            let text = self
                .fetch(track["trackContentId"].as_str().context("no track address")?, false)
                .await?;
            if !text.starts_with("WEBVTT") {
                bail!("the subtitles are not WebVTT");
            }
        }
        if let Some(image) = item["metadata"]["images"][0]["url"].as_str() {
            // A missing poster doesn't stop a real one either.
            let _ = self.fetch(image, false).await;
        }
        let announced = item["duration"].as_f64();
        if !item["contentType"]
            .as_str()
            .is_some_and(|kind| kind.contains("mpegurl"))
        {
            self.fetch(url, true).await?;
            return announced.context("the title has no duration");
        }
        let master = self.fetch(url, false).await?;
        if master.contains("TYPE=SUBTITLES") {
            bail!("side-loaded subtitles are doubled in the playlist");
        }
        let variant = playlist_addresses(&master)
            .next()
            .context("the playlist has no stream")?;
        let variant = join(url, variant)?;
        let playlist = self.fetch(&variant, false).await?;
        if let Some(map) = playlist
            .split("#EXT-X-MAP:URI=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
        {
            self.fetch(&join(&variant, map)?, false).await?;
        }
        for segment in playlist_addresses(&playlist).take(SEGMENTS_TO_FETCH) {
            self.fetch(&join(&variant, segment)?, false).await?;
        }
        if !playlist.contains("#EXT-X-ENDLIST") {
            bail!("the TV would treat this as a live stream");
        }
        let total = playlist
            .lines()
            .filter_map(|line| line.strip_prefix("#EXTINF:"))
            .filter_map(|line| line.split(',').next()?.trim().parse::<f64>().ok())
            .sum::<f64>();
        Ok(total)
    }

    async fn fetch(&self, url: &str, first_byte: bool) -> Result<String> {
        let mut request = self.http.get(url).header("Origin", RECEIVER_ORIGIN);
        if first_byte {
            request = request.header("Range", "bytes=0-1023");
        }
        let response = request.send().await?;
        let status = response.status();
        let readable = response
            .headers()
            .get("access-control-allow-origin")
            .is_some_and(|origin| origin == "*" || origin == RECEIVER_ORIGIN);
        let body = String::from_utf8_lossy(&response.bytes().await?).into_owned();
        self.state.lock().fetches.push(Fetch {
            url: url.into(),
            status: status.as_u16(),
            readable,
            body: if body.starts_with('#') || body.starts_with("WEBVTT") {
                body.clone()
            } else {
                String::new()
            },
        });
        if !status.is_success() {
            bail!("{url} answered {status}");
        }
        if !readable {
            bail!("{url} may not be read by the receiver page");
        }
        Ok(body)
    }
}

fn playlist_addresses(playlist: &str) -> impl Iterator<Item = &str> {
    playlist
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

fn join(base: &str, path: &str) -> Result<String> {
    Ok(url::Url::parse(base)?.join(path)?.to_string())
}
