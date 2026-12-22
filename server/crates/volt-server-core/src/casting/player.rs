//! One cast: a connection to a Chromecast that loads titles and follows playback.
//!
//! `CastHandle::start` spawns a task that owns the connection. Commands go in over
//! a channel and the latest state comes out over a `watch`, so callers never wait
//! on the TV.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, interval, sleep, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls;
use tracing::{debug, info, warn};

use super::protocol::{
    CastMessage, NS_CONNECTION, NS_HEARTBEAT, NS_MEDIA, NS_RECEIVER, read_message, write_message,
};

/// Google's Default Media Receiver. Needs no registration.
const MEDIA_RECEIVER_APP: &str = "CC1AD845";
const SENDER: &str = "sender-volt";
const PLATFORM: &str = "receiver-0";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const PING_INTERVAL: Duration = Duration::from_secs(5);
/// The device answers every ping, so this much silence means it is gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(16);
/// Launching the receiver on an old Chromecast takes a while.
const LAUNCH_LIMIT: Duration = Duration::from_secs(30);
const RECONNECT_ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastMedia {
    /// Chosen by the caller and repeated in [`CastStatus::load`], so a listener can
    /// tell which title a status is about.
    pub load: u64,
    pub url: String,
    pub content_type: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub image_url: Option<String>,
    pub duration_ms: Option<u64>,
    pub start_ms: u64,
    pub text_track: Option<CastSubtitle>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastSubtitle {
    pub url: String,
    pub name: String,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CastCommand {
    Load(Box<CastMedia>),
    Play,
    Pause,
    Seek(u64),
    /// 0.0 to 1.0
    SetVolume(f64),
    SetMuted(bool),
    /// Stop and return the TV to its home screen.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastPhase {
    Connecting,
    Loading,
    Buffering,
    Playing,
    Paused,
    /// The title played to its end.
    Finished,
    /// Stopped by someone, here or on the TV. The task is over.
    Stopped,
    /// The task is over; the text is for the person watching.
    Failed(String),
}

impl CastPhase {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Stopped | Self::Failed(_))
    }
}

#[derive(Debug, Clone)]
pub struct CastStatus {
    pub phase: CastPhase,
    /// Position at `updated_at`; see [`CastStatus::position_ms`].
    base_position_ms: u64,
    updated_at: Instant,
    pub duration_ms: Option<u64>,
    pub volume: Option<f64>,
    pub muted: bool,
    /// [`CastMedia::load`] of the latest title; 0 before the first.
    pub load: u64,
}

impl CastStatus {
    fn new() -> Self {
        Self {
            phase: CastPhase::Connecting,
            base_position_ms: 0,
            updated_at: Instant::now(),
            duration_ms: None,
            volume: None,
            muted: false,
            load: 0,
        }
    }

    /// The device only reports changes, so a playing title is counted forward.
    pub fn position_ms(&self) -> u64 {
        let position = match self.phase {
            CastPhase::Playing => {
                self.base_position_ms + self.updated_at.elapsed().as_millis() as u64
            }
            _ => self.base_position_ms,
        };
        self.duration_ms.map_or(position, |duration| position.min(duration))
    }

    fn set_position(&mut self, position_ms: u64) {
        self.base_position_ms = position_ms;
        self.updated_at = Instant::now();
    }

    fn set_phase(&mut self, phase: CastPhase) {
        let position = self.position_ms();
        self.set_position(position);
        self.phase = phase;
    }
}

#[derive(Debug, Clone)]
pub struct CastHandle {
    commands: mpsc::UnboundedSender<CastCommand>,
    status: watch::Receiver<CastStatus>,
}

impl CastHandle {
    /// Connects to `address` in the background. `Stop`, or dropping every handle,
    /// ends the cast.
    pub fn start(address: SocketAddr) -> Self {
        let (commands, inbox) = mpsc::unbounded_channel();
        let (updates, status) = watch::channel(CastStatus::new());
        tokio::spawn(run(address, inbox, updates));
        Self { commands, status }
    }

    /// `false` once the cast is over.
    pub fn send(&self, command: CastCommand) -> bool {
        self.commands.send(command).is_ok()
    }

    pub fn status(&self) -> CastStatus {
        self.status.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<CastStatus> {
        self.status.clone()
    }
}

/// The address this server has on the device's network, which is the one the
/// device can load the video from.
pub async fn local_address_towards(address: SocketAddr) -> Result<IpAddr> {
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
        .await
        .map_err(|_| anyhow!("the TV did not answer"))??;
    Ok(stream.local_addr()?.ip())
}

/// Why one connection ended.
enum Exit {
    /// The cast is over; the final phase is already set.
    Done,
    /// Try again.
    Lost(anyhow::Error),
}

async fn run(
    address: SocketAddr,
    mut inbox: mpsc::UnboundedReceiver<CastCommand>,
    updates: watch::Sender<CastStatus>,
) {
    let mut cast = Cast {
        updates,
        app: None,
        media_session: None,
        pending_load: None,
        load_request: None,
        unanswered: Vec::new(),
        after_load: Vec::new(),
        next_request: 0,
    };
    let mut failures = 0;
    loop {
        let error = match connect(address).await {
            Ok(stream) => {
                let established = Instant::now();
                match cast.converse(stream, &mut inbox).await {
                    Exit::Done => return,
                    Exit::Lost(error) => {
                        if established.elapsed() > SILENCE_LIMIT * 2 {
                            failures = 0;
                        }
                        error
                    }
                }
            }
            Err(error) => error,
        };
        failures += 1;
        debug!(%address, %error, failures, "chromecast connection failed");
        // A TV that was never reached is off or gone; one that dropped mid-film
        // has probably only lost Wi-Fi for a moment.
        if cast.app.is_none() || failures > RECONNECT_ATTEMPTS {
            warn!(%address, %error, "gave up on chromecast");
            cast.finish(CastPhase::Failed(
                "Can't reach this TV. Check that it's on and connected to your network.".into(),
            ));
            return;
        }
        sleep(Duration::from_secs(u64::from(failures))).await;
    }
}

struct App {
    session_id: String,
    transport_id: String,
}

struct Cast {
    updates: watch::Sender<CastStatus>,
    app: Option<App>,
    media_session: Option<i64>,
    /// Waiting for the receiver app to be ready.
    pending_load: Option<Box<CastMedia>>,
    /// Request id of the load the device has not answered yet.
    load_request: Option<u64>,
    /// Commands the device has not confirmed. Sent again after a lost connection,
    /// or a press of Pause during a Wi-Fi hiccup would do nothing.
    unanswered: Vec<(u64, CastCommand)>,
    /// Given while the title was still loading; the device can't take them yet.
    after_load: Vec<CastCommand>,
    next_request: u64,
}

type Writer = WriteHalf<TlsStream<TcpStream>>;

impl Cast {
    fn update(&self, change: impl FnOnce(&mut CastStatus)) {
        self.updates.send_modify(change);
    }

    fn finish(&self, phase: CastPhase) {
        self.update(|status| status.set_phase(phase));
    }

    async fn converse(
        &mut self,
        stream: TlsStream<TcpStream>,
        inbox: &mut mpsc::UnboundedReceiver<CastCommand>,
    ) -> Exit {
        let (reader, mut writer) = tokio::io::split(stream);
        // Reading a frame isn't cancel-safe, so it gets a task of its own.
        let (frames_in, mut frames) = mpsc::channel(32);
        let reading = tokio::spawn(read_frames(reader, frames_in));
        let exit = self.exchange(&mut writer, &mut frames, inbox).await;
        reading.abort();
        exit.unwrap_or_else(Exit::Lost)
    }

    async fn exchange(
        &mut self,
        writer: &mut Writer,
        frames: &mut mpsc::Receiver<Result<CastMessage>>,
        inbox: &mut mpsc::UnboundedReceiver<CastCommand>,
    ) -> Result<Exit> {
        self.send(writer, PLATFORM, NS_CONNECTION, connect_payload())
            .await?;
        if let Some(app) = &self.app {
            // Reconnected: carry on with the app that is still playing.
            let transport = app.transport_id.clone();
            self.send(writer, &transport, NS_CONNECTION, connect_payload())
                .await?;
            self.request(writer, &transport, NS_MEDIA, json!({ "type": "GET_STATUS" }))
                .await?;
            self.request(writer, PLATFORM, NS_RECEIVER, json!({ "type": "GET_STATUS" }))
                .await?;
            for (_, command) in std::mem::take(&mut self.unanswered) {
                self.command(writer, command).await?;
            }
        } else {
            self.request(
                writer,
                PLATFORM,
                NS_RECEIVER,
                json!({ "type": "LAUNCH", "appId": MEDIA_RECEIVER_APP }),
            )
            .await?;
        }

        let started = Instant::now();
        let mut last_heard = Instant::now();
        let mut ping = interval(PING_INTERVAL);
        loop {
            tokio::select! {
                frame = frames.recv() => {
                    let message = frame.context("connection closed")??;
                    last_heard = Instant::now();
                    if let Some(exit) = self.receive(writer, &message).await? {
                        return Ok(exit);
                    }
                }
                command = inbox.recv() => {
                    // No handle left: nobody can control this cast any more.
                    let command = command.unwrap_or(CastCommand::Stop);
                    if let Some(exit) = self.command(writer, command).await? {
                        return Ok(exit);
                    }
                }
                _ = ping.tick() => {
                    if last_heard.elapsed() > SILENCE_LIMIT {
                        bail!("no answer to pings");
                    }
                    if self.app.is_none() && started.elapsed() > LAUNCH_LIMIT {
                        self.finish(CastPhase::Failed(
                            "The TV didn't start playing. Turn it on and try again.".into(),
                        ));
                        return Ok(Exit::Done);
                    }
                    self.send(writer, PLATFORM, NS_HEARTBEAT, json!({ "type": "PING" })).await?;
                    if let Some(transport) = self.transport() {
                        self.request(writer, &transport, NS_MEDIA, json!({ "type": "GET_STATUS" })).await?;
                    }
                }
            }
        }
    }

    fn transport(&self) -> Option<String> {
        self.app.as_ref().map(|app| app.transport_id.clone())
    }

    async fn send(
        &self,
        writer: &mut Writer,
        destination: &str,
        namespace: &str,
        payload: Value,
    ) -> Result<()> {
        let message = CastMessage::json(SENDER, destination, namespace, &payload);
        timeout(CONNECT_TIMEOUT, write_message(writer, &message))
            .await
            .map_err(|_| anyhow!("the TV stopped accepting messages"))?
    }

    async fn request(
        &mut self,
        writer: &mut Writer,
        destination: &str,
        namespace: &str,
        mut payload: Value,
    ) -> Result<u64> {
        self.next_request += 1;
        payload["requestId"] = json!(self.next_request);
        self.send(writer, destination, namespace, payload).await?;
        Ok(self.next_request)
    }

    async fn command(&mut self, writer: &mut Writer, command: CastCommand) -> Result<Option<Exit>> {
        let before = self.next_request;
        // Noted first: the connection may break while sending.
        if !matches!(command, CastCommand::Load(_) | CastCommand::Stop) {
            self.unanswered.push((before + 1, command.clone()));
        }
        let exit = self.perform(writer, command).await?;
        if self.next_request == before {
            self.unanswered.retain(|(request, _)| *request <= before);
        }
        Ok(exit)
    }

    async fn perform(&mut self, writer: &mut Writer, command: CastCommand) -> Result<Option<Exit>> {
        let loading = self.load_request.is_some() || self.pending_load.is_some();
        match command {
            CastCommand::Play | CastCommand::Pause | CastCommand::Seek(_) if loading => {
                self.after_load.push(command);
            }
            CastCommand::Load(media) => {
                self.after_load.clear();
                self.update(|status| {
                    status.phase = CastPhase::Loading;
                    status.set_position(media.start_ms);
                    status.duration_ms = media.duration_ms;
                    status.load = media.load;
                });
                self.pending_load = Some(media);
                self.load_pending(writer).await?;
            }
            CastCommand::Play => {
                self.media_request(writer, json!({ "type": "PLAY" })).await?;
            }
            CastCommand::Pause => {
                self.media_request(writer, json!({ "type": "PAUSE" })).await?;
            }
            CastCommand::Seek(position_ms) => {
                self.update(|status| status.set_position(position_ms));
                self.media_request(
                    writer,
                    json!({ "type": "SEEK", "currentTime": position_ms as f64 / 1000.0 }),
                )
                .await?;
            }
            CastCommand::SetVolume(level) => {
                let level = level.clamp(0.0, 1.0);
                self.update(|status| status.volume = Some(level));
                self.request(
                    writer,
                    PLATFORM,
                    NS_RECEIVER,
                    json!({ "type": "SET_VOLUME", "volume": { "level": level } }),
                )
                .await?;
            }
            CastCommand::SetMuted(muted) => {
                self.update(|status| status.muted = muted);
                self.request(
                    writer,
                    PLATFORM,
                    NS_RECEIVER,
                    json!({ "type": "SET_VOLUME", "volume": { "muted": muted } }),
                )
                .await?;
            }
            CastCommand::Stop => {
                if let Some(app) = &self.app {
                    let stop = json!({ "type": "STOP", "sessionId": app.session_id });
                    self.request(writer, PLATFORM, NS_RECEIVER, stop).await?;
                }
                self.finish(CastPhase::Stopped);
                return Ok(Some(Exit::Done));
            }
        }
        Ok(None)
    }

    /// Commands for the current title; dropped while there is none.
    async fn media_request(&mut self, writer: &mut Writer, mut payload: Value) -> Result<()> {
        if let (Some(transport), Some(session)) = (self.transport(), self.media_session) {
            payload["mediaSessionId"] = json!(session);
            self.request(writer, &transport, NS_MEDIA, payload).await?;
        }
        Ok(())
    }

    async fn load_pending(&mut self, writer: &mut Writer) -> Result<()> {
        let Some(transport) = self.transport() else {
            return Ok(());
        };
        let Some(media) = self.pending_load.take() else {
            return Ok(());
        };
        self.media_session = None;
        let payload = load_payload(&media);
        let request = self.next_request + 1;
        self.load_request = Some(request);
        // Whatever was meant for the previous title no longer matters.
        self.unanswered = vec![(request, CastCommand::Load(media))];
        self.request(writer, &transport, NS_MEDIA, payload).await?;
        Ok(())
    }

    async fn receive(
        &mut self,
        writer: &mut Writer,
        message: &CastMessage,
    ) -> Result<Option<Exit>> {
        let payload = message.value();
        let kind = payload["type"].as_str().unwrap_or_default();
        if let Some(answered) = payload["requestId"].as_u64().filter(|request| *request > 0) {
            self.unanswered.retain(|(request, _)| *request != answered);
        }
        match (message.namespace.as_str(), kind) {
            (NS_HEARTBEAT, "PING") => {
                self.send(writer, &message.source, NS_HEARTBEAT, json!({ "type": "PONG" }))
                    .await?;
            }
            (NS_CONNECTION, "CLOSE") => {
                if self.transport().as_deref() == Some(message.source.as_str()) {
                    self.finish(CastPhase::Stopped);
                    return Ok(Some(Exit::Done));
                }
                if message.source == PLATFORM {
                    bail!("the TV closed the connection");
                }
            }
            (NS_RECEIVER, "RECEIVER_STATUS") => {
                return self.receiver_status(writer, &payload["status"]).await;
            }
            (NS_RECEIVER, "LAUNCH_ERROR") => {
                self.finish(CastPhase::Failed("The TV refused to start playing.".into()));
                return Ok(Some(Exit::Done));
            }
            (NS_MEDIA, "MEDIA_STATUS") => {
                if let Some(exit) = self.media_status(&payload) {
                    return Ok(Some(exit));
                }
                if self.load_request.is_none() && self.pending_load.is_none() {
                    for command in std::mem::take(&mut self.after_load) {
                        self.command(writer, command).await?;
                    }
                }
            }
            (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED") => {
                let answered = payload["requestId"].as_u64();
                if answered.is_some() && answered == self.load_request {
                    self.load_request = None;
                    // Cancelled by a newer load of ours is not a failure.
                    if kind == "LOAD_FAILED" && self.pending_load.is_none() {
                        info!(%payload, "chromecast could not load the title");
                        self.finish(CastPhase::Failed("This TV can't play this title.".into()));
                        return Ok(Some(self.quit(writer).await));
                    }
                }
            }
            _ => {}
        }
        Ok(None)
    }

    async fn quit(&mut self, writer: &mut Writer) -> Exit {
        if let Some(app) = &self.app {
            let stop = json!({ "type": "STOP", "sessionId": app.session_id });
            let _ = self.request(writer, PLATFORM, NS_RECEIVER, stop).await;
        }
        Exit::Done
    }

    async fn receiver_status(
        &mut self,
        writer: &mut Writer,
        status: &Value,
    ) -> Result<Option<Exit>> {
        self.update(|state| {
            if let Some(level) = status["volume"]["level"].as_f64() {
                state.volume = Some(level);
            }
            if let Some(muted) = status["volume"]["muted"].as_bool() {
                state.muted = muted;
            }
        });
        // A device with nothing running leaves the list out.
        let none = Vec::new();
        let applications = status["applications"].as_array().unwrap_or(&none);
        if let Some(app) = &self.app {
            // Someone started another app, or closed ours with the TV remote.
            if !applications
                .iter()
                .any(|running| running["sessionId"].as_str() == Some(&app.session_id))
            {
                self.finish(CastPhase::Stopped);
                return Ok(Some(Exit::Done));
            }
            return Ok(None);
        }
        let ready = applications.iter().find_map(|running| {
            (running["appId"].as_str() == Some(MEDIA_RECEIVER_APP)).then_some(())?;
            Some(App {
                session_id: running["sessionId"].as_str()?.to_string(),
                transport_id: running["transportId"].as_str()?.to_string(),
            })
        });
        if let Some(app) = ready {
            let transport = app.transport_id.clone();
            self.app = Some(app);
            self.send(writer, &transport, NS_CONNECTION, connect_payload())
                .await?;
            self.load_pending(writer).await?;
        }
        Ok(None)
    }

    fn media_status(&mut self, payload: &Value) -> Option<Exit> {
        let answers_load = self.load_request.is_some()
            && payload["requestId"].as_u64() == self.load_request;
        for status in payload["status"].as_array().into_iter().flatten() {
            let session = status["mediaSessionId"].as_i64();
            if answers_load {
                self.load_request = None;
                self.media_session = session;
            } else if self.load_request.is_some() || self.pending_load.is_some() {
                continue; // About the title being replaced.
            } else if session != self.media_session {
                if self.media_session.is_some() && status["playerState"] != "IDLE" {
                    // Another phone is now playing something on this TV.
                    self.finish(CastPhase::Stopped);
                    return Some(Exit::Done);
                }
                continue;
            }
            let phase = match status["playerState"].as_str().unwrap_or_default() {
                "PLAYING" => CastPhase::Playing,
                "PAUSED" => CastPhase::Paused,
                "BUFFERING" => CastPhase::Buffering,
                "LOADING" => CastPhase::Loading,
                "IDLE" => match status["idleReason"].as_str() {
                    Some("FINISHED") => CastPhase::Finished,
                    Some("ERROR") => {
                        CastPhase::Failed("The TV had a problem playing this title.".into())
                    }
                    Some("CANCELLED" | "INTERRUPTED") => CastPhase::Stopped,
                    _ => continue,
                },
                _ => continue,
            };
            let over = phase.is_over();
            self.update(|state| {
                state.set_phase(phase.clone());
                if let Some(seconds) = status["currentTime"].as_f64().filter(|value| *value >= 0.0)
                {
                    // The final report often says 0; keep where it really ended.
                    if !over && phase != CastPhase::Finished {
                        state.set_position((seconds * 1000.0) as u64);
                    }
                }
                if let Some(seconds) = status["media"]["duration"]
                    .as_f64()
                    .filter(|value| *value > 0.0)
                {
                    state.duration_ms = Some((seconds * 1000.0) as u64);
                }
                if phase == CastPhase::Finished
                    && let Some(duration) = state.duration_ms
                {
                    state.set_position(duration);
                }
            });
            if phase == CastPhase::Finished {
                self.media_session = None;
            }
            if over {
                return Some(Exit::Done);
            }
        }
        None
    }
}

fn connect_payload() -> Value {
    json!({ "type": "CONNECT", "origin": {}, "userAgent": "Volt" })
}

fn load_payload(media: &CastMedia) -> Value {
    let hls = media.content_type.contains("mpegurl");
    let mut metadata = json!({ "metadataType": 0, "title": media.title });
    if let Some(subtitle) = &media.subtitle {
        metadata["subtitle"] = json!(subtitle);
    }
    if let Some(image) = &media.image_url {
        metadata["images"] = json!([{ "url": image }]);
    }
    let mut item = json!({
        "contentId": media.url,
        "contentUrl": media.url,
        "contentType": media.content_type,
        "streamType": "BUFFERED",
        "metadata": metadata,
    });
    if let Some(duration) = media.duration_ms {
        item["duration"] = json!(duration as f64 / 1000.0);
    }
    if hls {
        item["hlsSegmentFormat"] = json!("fmp4");
        item["hlsVideoSegmentFormat"] = json!("fmp4");
    }
    let mut load = json!({
        "type": "LOAD",
        "autoplay": true,
        "currentTime": media.start_ms as f64 / 1000.0,
    });
    if let Some(track) = &media.text_track {
        item["tracks"] = json!([{
            "trackId": 1,
            "type": "TEXT",
            "subtype": "SUBTITLES",
            "trackContentId": track.url,
            "trackContentType": "text/vtt",
            "name": track.name,
            "language": track.language.as_deref().unwrap_or("und"),
        }]);
        load["activeTrackIds"] = json!([1]);
    }
    load["media"] = item;
    load
}

async fn read_frames(
    mut reader: ReadHalf<TlsStream<TcpStream>>,
    frames: mpsc::Sender<Result<CastMessage>>,
) {
    loop {
        let frame = read_message(&mut reader).await;
        let failed = frame.is_err();
        if frames.send(frame).await.is_err() || failed {
            return;
        }
    }
}

async fn connect(address: SocketAddr) -> Result<TlsStream<TcpStream>> {
    timeout(CONNECT_TIMEOUT, async {
        let stream = TcpStream::connect(address).await?;
        stream.set_nodelay(true)?;
        let name = rustls::pki_types::ServerName::IpAddress(address.ip().into());
        Ok(TlsConnector::from(tls_config()?)
            .connect(name, stream)
            .await?)
    })
    .await
    .map_err(|_| anyhow!("the TV did not answer"))?
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(DeviceCertificate(provider)))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Every Chromecast makes its own certificate, so there is nothing to check it
/// against. The connection never carries sign-ins: only a title's name and a
/// stream address that works for that one title.
#[derive(Debug)]
struct DeviceCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for DeviceCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::super::simulator::Simulator;
    use super::*;
    use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE};

    struct Living {
        tv: Simulator,
        cast: CastHandle,
        video: String,
    }

    async fn living_room(speed: f64) -> Living {
        let tv = Simulator::start(([127, 0, 0, 1], 0).into(), speed)
            .await
            .unwrap();
        let files = axum::Router::new().route(
            "/film.mp4",
            axum::routing::get(|| async {
                (
                    [(ACCESS_CONTROL_ALLOW_ORIGIN, "*"), (CONTENT_TYPE, "video/mp4")],
                    "film",
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let video = format!("http://{}/film.mp4", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, files).await });
        let cast = CastHandle::start(tv.address);
        Living { tv, cast, video }
    }

    impl Living {
        fn load(&self, load: u64, url: &str) {
            self.cast.send(CastCommand::Load(Box::new(CastMedia {
                load,
                url: url.into(),
                content_type: "video/mp4".into(),
                title: "Film".into(),
                subtitle: None,
                image_url: None,
                duration_ms: Some(60_000),
                start_ms: 5_000,
                text_track: None,
            })));
        }

        async fn until(&self, wanted: impl Fn(&CastStatus) -> bool) -> CastStatus {
            let mut status = self.cast.watch();
            timeout(Duration::from_secs(10), status.wait_for(|status| wanted(status)))
                .await
                .unwrap_or_else(|_| panic!("still {:?}", self.cast.status()))
                .unwrap()
                .clone()
        }
    }

    #[tokio::test]
    async fn plays_pauses_seeks_and_stops() {
        let room = living_room(1.0).await;
        room.load(7, &room.video);
        let playing = room.until(|status| status.phase == CastPhase::Playing).await;
        assert_eq!(playing.load, 7);
        assert!((5_000..7_000).contains(&playing.position_ms()));

        room.cast.send(CastCommand::Pause);
        room.until(|status| status.phase == CastPhase::Paused).await;
        room.cast.send(CastCommand::Seek(30_000));
        room.cast.send(CastCommand::SetVolume(0.25));
        room.cast.send(CastCommand::Play);
        let resumed = room.until(|status| status.phase == CastPhase::Playing).await;
        assert!((30_000..32_000).contains(&resumed.position_ms()));
        room.until(|status| status.volume == Some(0.25)).await;
        assert_eq!(room.tv.snapshot().volume, 0.25);

        room.cast.send(CastCommand::Stop);
        room.until(|status| status.phase == CastPhase::Stopped).await;
        timeout(Duration::from_secs(5), async {
            while room.tv.snapshot().running {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the TV returns to its home screen");
        assert!(!room.cast.send(CastCommand::Play));
    }

    #[tokio::test]
    async fn the_end_and_the_tv_remote_are_noticed() {
        let room = living_room(100.0).await;
        room.load(1, &room.video);
        let finished = room.until(|status| status.phase == CastPhase::Finished).await;
        assert_eq!(finished.position_ms(), 60_000);

        room.load(2, &room.video);
        room.until(|status| status.load == 2 && status.phase == CastPhase::Playing)
            .await;
        room.tv.pause();
        room.until(|status| status.phase == CastPhase::Paused).await;
        room.tv.close_app();
        room.until(|status| status.phase == CastPhase::Stopped).await;
    }

    #[tokio::test]
    async fn a_dropped_connection_does_not_end_the_film() {
        let room = living_room(1.0).await;
        room.load(1, &room.video);
        room.until(|status| status.phase == CastPhase::Playing).await;
        room.tv.cut_connections();
        room.cast.send(CastCommand::Pause);
        room.until(|status| status.phase == CastPhase::Paused).await;
        assert_eq!(room.tv.snapshot().loads.len(), 1);
    }

    #[tokio::test]
    async fn commands_given_while_loading_are_kept() {
        let room = living_room(1.0).await;
        room.load(1, &room.video);
        room.cast.send(CastCommand::Seek(20_000));
        room.cast.send(CastCommand::Pause);
        room.until(|status| status.phase == CastPhase::Paused && status.position_ms() >= 20_000)
            .await;
    }

    #[tokio::test]
    async fn failures_say_what_happened() {
        let room = living_room(1.0).await;
        room.load(1, &format!("{}.missing", room.video));
        room.until(|status| matches!(&status.phase, CastPhase::Failed(why) if why.contains("can't play")))
            .await;

        // Nothing listens on the port of a listener that is gone.
        let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = gone.local_addr().unwrap();
        drop(gone);
        let mut status = CastHandle::start(address).watch();
        let failed = timeout(Duration::from_secs(10), async move {
            while !status.borrow_and_update().phase.is_over() {
                status.changed().await.unwrap();
            }
            status.borrow().phase.clone()
        })
        .await
        .unwrap();
        assert!(matches!(failed, CastPhase::Failed(why) if why.contains("Can't reach")));
    }
}
