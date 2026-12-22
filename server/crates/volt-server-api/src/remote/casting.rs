//! Watching on a Chromecast: one supervisor task per TV keeps Volt's side of the
//! playback (permissions, progress, next episode) in step with the device.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use parking_lot::Mutex;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{MissedTickBehavior, interval};
use tracing::{debug, warn};
use volt_model::identity::ids::{PlaybackSessionId, SessionId, UserId};
use volt_model::playback::model::{
    EndPlaybackSessionInput, PlaybackAudioTrackOption, PlaybackDecisionInput, PlaybackItemKind,
    PlaybackMethod,
    PlaybackProgressInput, PlaybackReasonCode, PlaybackSubtitleTrackOption, StartPlaybackInput,
};
use volt_server_core::App;
use volt_server_core::casting::player::local_address_towards;
use volt_server_core::casting::{
    CastCommand, CastDevice, CastHandle, CastMedia, CastPhase, CastStatus, CastSubtitle,
};

use super::command::RemoteCommand;
use super::{NowPlaying, RemoteHub, RemoteTrack, Target, TargetKind};

const REPORT_INTERVAL: Duration = Duration::from_secs(10);
/// One failed report can be a busy database. Two mean the owner ended the stream,
/// the viewer signed out or lost access.
const REPORT_FAILURES: u32 = 2;
/// How long the reason a cast ended stays on the device's card.
const ERROR_LIFETIME: Duration = Duration::from_secs(60);

/// What the caller hears when something can't be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub status: StatusCode,
    pub message: String,
}

impl Refusal {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Casts {
    active: Mutex<HashMap<String, Cast>>,
    errors: Mutex<HashMap<String, (UserId, String, Instant)>>,
    /// Numbers casts and titles.
    ids: AtomicU64,
}

/// What the rest of the server sees of a supervisor.
struct Cast {
    id: u64,
    device: CastDevice,
    user: UserId,
    user_name: String,
    handle: CastHandle,
    now: NowPlaying,
    error: Option<String>,
    requests: UnboundedSender<Request>,
}

enum Request {
    Title(Box<Title>),
    Next,
    Previous,
    Audio(u32),
    Subtitle(Option<u32>),
}

/// Who a cast plays for. Permissions are looked up again for every step, so
/// signing out or losing access ends the cast.
#[derive(Debug, Clone)]
pub(crate) struct CastViewer {
    pub session: SessionId,
    pub user: UserId,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TitleRequest {
    pub playable_ref: String,
    /// `None` resumes where the viewer left off.
    pub position_ms: Option<u64>,
    pub audio: Option<u32>,
    pub subtitle: Option<u32>,
    pub autoplay_next: bool,
}

/// A started playback session and how to show it.
struct Title {
    load: u64,
    viewer: CastViewer,
    playback: PlaybackSessionId,
    playable_ref: String,
    next: Option<String>,
    previous: Option<String>,
    autoplay_next: bool,
    audio_tracks: Vec<PlaybackAudioTrackOption>,
    subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    audio: Option<u32>,
    subtitle: Option<u32>,
    media: CastMedia,
    now: NowPlaying,
}

/// Tracks to look for in the next episode, whose indexes differ.
#[derive(Debug, Clone, Default)]
struct TrackTaste {
    audio_language: Option<String>,
    subtitle: Option<(Option<String>, bool)>,
}

impl TrackTaste {
    fn of(title: &Title) -> Self {
        Self {
            audio_language: title.audio.and_then(|index| {
                let track = title.audio_tracks.iter().find(|t| t.stream_index == index)?;
                track.language.clone()
            }),
            subtitle: title.subtitle.and_then(|index| {
                let track = title
                    .subtitle_tracks
                    .iter()
                    .find(|t| t.stream_index == index)?;
                Some((track.language.clone(), track.is_forced))
            }),
        }
    }

    fn audio(&self, tracks: &[PlaybackAudioTrackOption]) -> Option<u32> {
        let language = self.audio_language.as_ref()?;
        tracks
            .iter()
            .find(|track| track.language.as_ref() == Some(language))
            .map(|track| track.stream_index)
    }

    fn subtitle(&self, tracks: &[PlaybackSubtitleTrackOption]) -> Option<u32> {
        let (language, forced) = self.subtitle.as_ref()?;
        tracks
            .iter()
            .filter(|track| track.language == *language)
            .min_by_key(|track| track.is_forced != *forced)
            .map(|track| track.stream_index)
    }
}

impl RemoteHub {
    pub(super) fn cast_targets(&self, user: UserId) -> Vec<Target> {
        let active = self.casts.active.lock();
        let mut devices = self.directory.devices();
        // A device in use stays listed when it stops announcing itself.
        for cast in active.values() {
            if !devices.iter().any(|device| device.id == cast.device.id) {
                devices.push(cast.device.clone());
            }
        }
        devices
            .into_iter()
            .map(|device| {
                let mut target = Target {
                    id: cast_target_id(&device),
                    kind: TargetKind::Chromecast,
                    name: device.name.clone(),
                    volume: None,
                    muted: false,
                    playing: None,
                    age_ms: 0,
                    connecting: false,
                    busy_with: None,
                    error: self.casts.recent_error(&device.id, user),
                    navigable: false,
                };
                match active.get(&device.id) {
                    Some(cast) if cast.user == user => {
                        let status = cast.handle.status();
                        target.volume = status.volume;
                        target.muted = status.muted;
                        target.connecting = matches!(
                            status.phase,
                            CastPhase::Connecting | CastPhase::Loading
                        );
                        target.error = cast.error.clone();
                        target.playing = Some(now_playing(&cast.now, &status));
                    }
                    // What someone else watches is their business.
                    Some(cast) => target.busy_with = Some(cast.user_name.clone()),
                    None => {}
                }
                target
            })
            .collect()
    }

    pub(super) fn cast_device(&self, target_id: &str) -> Option<CastDevice> {
        let id = target_id.strip_prefix("cast-")?;
        self.directory.device(id).or_else(|| {
            let active = self.casts.active.lock();
            active.get(id).map(|cast| cast.device.clone())
        })
    }

    /// Starts `request` on `device`, replacing what this viewer played there.
    pub(super) async fn cast(
        self: &Arc<Self>,
        device: CastDevice,
        viewer: CastViewer,
        request: TitleRequest,
    ) -> Result<(), Refusal> {
        self.check_free(&device, viewer.user)?;
        let base = self.stream_address(&device).await?;
        let title = self
            .prepare(&device, &base, viewer.clone(), request, None, true)
            .await?;
        let playback = title.playback;
        let start_ms = title.media.start_ms;

        let refused = {
            let mut active = self.casts.active.lock();
            match active.get(&device.id) {
                Some(cast) if cast.user != viewer.user => Some(title),
                Some(cast) => match cast.requests.send(Request::Title(Box::new(title))) {
                    Ok(()) => None,
                    // That cast is ending right now; start a fresh one.
                    Err(error) => {
                        let Request::Title(title) = error.0 else {
                            unreachable!("the same request comes back")
                        };
                        self.supervise_new(&mut active, &device, base, *title);
                        None
                    }
                },
                None => {
                    self.supervise_new(&mut active, &device, base, title);
                    None
                }
            }
        };
        if refused.is_some() {
            self.end(&viewer, playback, start_ms).await;
            return self.check_free(&device, viewer.user);
        }
        self.casts.errors.lock().remove(&device.id);
        self.notify_all();
        Ok(())
    }

    fn check_free(&self, device: &CastDevice, user: UserId) -> Result<(), Refusal> {
        match self.casts.active.lock().get(&device.id) {
            Some(cast) if cast.user != user => Err(Refusal::new(
                StatusCode::CONFLICT,
                format!("{} is watching on {}.", cast.user_name, device.name),
            )),
            _ => Ok(()),
        }
    }

    fn supervise_new(
        self: &Arc<Self>,
        active: &mut HashMap<String, Cast>,
        device: &CastDevice,
        base: String,
        title: Title,
    ) {
        let handle = CastHandle::start(device.address);
        handle.send(CastCommand::Load(Box::new(title.media.clone())));
        let (requests, inbox) = unbounded_channel();
        let id = self.casts.ids.fetch_add(1, Ordering::Relaxed);
        active.insert(
            device.id.clone(),
            Cast {
                id,
                device: device.clone(),
                user: title.viewer.user,
                user_name: title.viewer.name.clone(),
                handle: handle.clone(),
                now: title.now.clone(),
                error: None,
                requests,
            },
        );
        let supervisor = Supervisor {
            hub: self.clone(),
            id,
            device: device.clone(),
            base,
            handle,
            title,
            failures: 0,
        };
        tokio::spawn(supervisor.run(inbox));
    }

    pub(super) fn cast_command(
        &self,
        device: &CastDevice,
        user: UserId,
        command: RemoteCommand,
    ) -> Result<(), Refusal> {
        let active = self.casts.active.lock();
        let cast = active
            .get(&device.id)
            .filter(|cast| cast.user == user)
            .ok_or_else(|| {
                Refusal::new(
                    StatusCode::CONFLICT,
                    format!("You're not playing anything on {}.", device.name),
                )
            })?;
        let index = |index: i64| {
            u32::try_from(index)
                .map_err(|_| Refusal::new(StatusCode::BAD_REQUEST, "Unknown track."))
        };
        let delivered = match command {
            RemoteCommand::Play => cast.handle.send(CastCommand::Play),
            RemoteCommand::Pause => cast.handle.send(CastCommand::Pause),
            RemoteCommand::Seek { position_ms } => {
                let end = cast.handle.status().duration_ms.unwrap_or(u64::MAX);
                cast.handle.send(CastCommand::Seek(position_ms.min(end)))
            }
            RemoteCommand::Stop => cast.handle.send(CastCommand::Stop),
            RemoteCommand::Volume { level } => cast.handle.send(CastCommand::SetVolume(level)),
            RemoteCommand::Mute { muted } => cast.handle.send(CastCommand::SetMuted(muted)),
            RemoteCommand::Next => cast.requests.send(Request::Next).is_ok(),
            RemoteCommand::Previous => cast.requests.send(Request::Previous).is_ok(),
            RemoteCommand::Audio { index: track } => {
                cast.requests.send(Request::Audio(index(track)?)).is_ok()
            }
            RemoteCommand::Subtitle { index: track } => {
                let track = track.filter(|track| *track >= 0).map(index).transpose()?;
                cast.requests.send(Request::Subtitle(track)).is_ok()
            }
            RemoteCommand::Press { .. } | RemoteCommand::Text { .. } => {
                return Err(Refusal::new(
                    StatusCode::BAD_REQUEST,
                    "A Chromecast has no menus to move around in.",
                ));
            }
        };
        if delivered {
            Ok(())
        } else {
            Err(Refusal::new(StatusCode::CONFLICT, "Playback has just ended."))
        }
    }

    /// This server's address as the TV can reach it. Also the first sign that the TV
    /// is on, because it asks which of our addresses is on the TV's network.
    async fn stream_address(&self, device: &CastDevice) -> Result<String, Refusal> {
        if let Some(url) = &self.directory.settings().base_url {
            return Ok(url.as_str().trim_end_matches('/').to_string());
        }
        let unreachable_server = || {
            Refusal::new(
                StatusCode::CONFLICT,
                "Your TV can't reach this VOLT server, because the server only accepts \
                 connections from its own computer. Start it with an address on your network, \
                 such as --listen 0.0.0.0:7070.",
            )
        };
        let listen = self.listen.ok_or_else(unreachable_server)?;
        let local = local_address_towards(device.address).await.map_err(|error| {
            debug!(device = device.name, %error, "chromecast is not reachable");
            Refusal::new(
                StatusCode::BAD_GATEWAY,
                format!(
                    "Can't reach {}. Check that it's on and connected to your network.",
                    device.name
                ),
            )
        })?;
        base_url(listen, local).ok_or_else(unreachable_server)
    }

    /// Checks permissions and starts a playback session for the device. The caller
    /// must load it on the TV or end it.
    async fn prepare(
        self: &Arc<Self>,
        device: &CastDevice,
        base: &str,
        viewer: CastViewer,
        request: TitleRequest,
        taste: Option<TrackTaste>,
        drop_pending_subtitle: bool,
    ) -> Result<Title, Refusal> {
        let app = self.app.clone();
        let device = device.clone();
        let base = base.to_string();
        let load = self.casts.ids.fetch_add(1, Ordering::Relaxed) + 1;
        blocking(move || {
            prepare_title(
                &app,
                &device,
                &base,
                load,
                viewer,
                request,
                taste,
                drop_pending_subtitle,
            )
        })
        .await
    }

    async fn end(&self, viewer: &CastViewer, playback: PlaybackSessionId, position_ms: u64) {
        let app = self.app.clone();
        let session = viewer.session;
        let ended = blocking(move || {
            let actor = app
                .actor_for_active_session(session, false)
                .map_err(internal)?;
            app.end_playback_session(
                &actor,
                &EndPlaybackSessionInput {
                    playback_session_id: playback,
                    position_ms,
                },
            )
            .map_err(internal)
        })
        .await;
        if let Err(refusal) = ended {
            // Already ended by the owner, or by signing out; it also expires by itself.
            debug!(%playback, reason = refusal.message, "cast session was already over");
        }
    }
}

impl Casts {
    fn recent_error(&self, device: &str, user: UserId) -> Option<String> {
        let mut errors = self.errors.lock();
        errors.retain(|_, (_, _, at)| at.elapsed() < ERROR_LIFETIME);
        errors
            .get(device)
            .filter(|(owner, _, _)| *owner == user)
            .map(|(_, message, _)| message.clone())
    }
}

struct Supervisor {
    hub: Arc<RemoteHub>,
    id: u64,
    device: CastDevice,
    base: String,
    handle: CastHandle,
    title: Title,
    failures: u32,
}

impl Supervisor {
    async fn run(mut self, mut requests: UnboundedReceiver<Request>) {
        let mut status = self.handle.watch();
        let mut report = interval(REPORT_INTERVAL);
        report.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last_phase = CastPhase::Connecting;
        let error = loop {
            tokio::select! {
                // Requests first: "next" pressed at the very end must not play two.
                biased;
                Some(request) = requests.recv() => self.request(request).await,
                changed = status.changed() => {
                    let now = status.borrow_and_update().clone();
                    if now.phase.is_over() {
                        break match now.phase {
                            CastPhase::Failed(message) => Some(message),
                            _ => None,
                        };
                    }
                    if changed.is_err() {
                        break None;
                    }
                    if now.load != self.title.load {
                        continue;
                    }
                    if now.phase == CastPhase::Finished {
                        if !self.play_next_automatically().await {
                            self.handle.send(CastCommand::Stop);
                        }
                    } else if now.phase != last_phase {
                        // Pausing is saved at once, so the position survives a power cut.
                        self.report().await;
                    }
                    last_phase = now.phase;
                    self.hub.notify(self.title.viewer.user);
                }
                _ = report.tick() => self.report().await,
            }
        };

        // Requests sent from here on fail, so a new title starts its own cast.
        requests.close();
        self.hub
            .end(&self.title.viewer, self.title.playback, self.position())
            .await;
        // One that slipped in just before gets a new cast too.
        let mut waiting = None;
        while let Ok(request) = requests.try_recv() {
            if let Request::Title(title) = request {
                waiting = Some(title);
            }
        }
        {
            let mut active = self.hub.casts.active.lock();
            let shown = match active.get(&self.device.id) {
                Some(cast) if cast.id == self.id => active
                    .remove(&self.device.id)
                    .and_then(|cast| error.or(cast.error)),
                _ => None,
            };
            if let Some(message) = shown {
                self.hub.casts.errors.lock().insert(
                    self.device.id.clone(),
                    (self.title.viewer.user, message, Instant::now()),
                );
            }
            if let Some(title) = waiting {
                self.hub
                    .supervise_new(&mut active, &self.device, self.base.clone(), *title);
            }
        }
        self.hub.notify_all();
    }

    /// Where the current title is. Before the TV has it, where it will start.
    fn position(&self) -> u64 {
        let status = self.handle.status();
        if status.load == self.title.load {
            status.position_ms()
        } else {
            self.title.media.start_ms
        }
    }

    async fn request(&mut self, request: Request) {
        let position = self.position();
        let again = |title: &Title| TitleRequest {
            playable_ref: title.playable_ref.clone(),
            position_ms: Some(position),
            audio: title.audio,
            subtitle: title.subtitle,
            autoplay_next: title.autoplay_next,
        };
        match request {
            Request::Title(title) => self.replace(*title, position).await,
            Request::Next => match self.title.next.clone() {
                Some(next) => self.play(next).await,
                None => self.show_error(Some("There's no next episode.".into())),
            },
            Request::Previous => match self.title.previous.clone() {
                Some(previous) => self.play(previous).await,
                None => {
                    self.handle.send(CastCommand::Seek(0));
                }
            },
            Request::Audio(index) => {
                let request = TitleRequest {
                    audio: Some(index),
                    ..again(&self.title)
                };
                self.start(request, None).await;
            }
            Request::Subtitle(index) => {
                let request = TitleRequest {
                    subtitle: index,
                    ..again(&self.title)
                };
                self.start(request, None).await;
            }
        }
    }

    async fn play(&mut self, playable_ref: String) {
        let request = TitleRequest {
            playable_ref,
            autoplay_next: self.title.autoplay_next,
            ..TitleRequest::default()
        };
        let taste = TrackTaste::of(&self.title);
        self.start(request, Some(taste)).await;
    }

    async fn play_next_automatically(&mut self) -> bool {
        let Some(next) = self
            .title
            .next
            .clone()
            .filter(|_| self.title.autoplay_next)
        else {
            return false;
        };
        let finished = self.title.load;
        self.play(next).await;
        self.title.load != finished
    }

    /// Keeps the current title playing when the new one can't start.
    async fn start(&mut self, request: TitleRequest, taste: Option<TrackTaste>) {
        let drop_pending = taste.is_some();
        let prepared = self
            .hub
            .prepare(
                &self.device,
                &self.base,
                self.title.viewer.clone(),
                request,
                taste,
                drop_pending,
            )
            .await;
        match prepared {
            Ok(title) => {
                let position = self.position();
                self.replace(title, position).await;
            }
            Err(refusal) => self.show_error(Some(refusal.message)),
        }
    }

    async fn replace(&mut self, title: Title, position: u64) {
        self.handle
            .send(CastCommand::Load(Box::new(title.media.clone())));
        let old = std::mem::replace(&mut self.title, title);
        self.failures = 0;
        if let Some(cast) = self.hub.casts.active.lock().get_mut(&self.device.id)
            && cast.id == self.id
        {
            cast.now = self.title.now.clone();
            cast.user_name = self.title.viewer.name.clone();
        }
        self.show_error(None);
        self.hub.end(&old.viewer, old.playback, position).await;
    }

    fn show_error(&self, error: Option<String>) {
        if let Some(cast) = self.hub.casts.active.lock().get_mut(&self.device.id)
            && cast.id == self.id
        {
            cast.error = error;
        }
        self.hub.notify(self.title.viewer.user);
    }

    async fn report(&mut self) {
        let status = self.handle.status();
        if status.load != self.title.load || status.phase == CastPhase::Finished {
            return;
        }
        let app = self.hub.app.clone();
        let session = self.title.viewer.session;
        let input = PlaybackProgressInput {
            playback_session_id: self.title.playback,
            position_ms: status.position_ms(),
            is_paused: Some(status.phase == CastPhase::Paused),
            is_muted: Some(status.muted),
            volume_level: status.volume.map(|level| (level * 100.0).round() as u32),
        };
        let reported = blocking(move || {
            let actor = app
                .actor_for_active_session(session, false)
                .map_err(internal)?;
            app.report_playback_progress(&actor, &input)
                .map_err(internal)
        })
        .await;
        match reported {
            Ok(_) => self.failures = 0,
            Err(refusal) => {
                self.failures += 1;
                if self.failures >= REPORT_FAILURES {
                    warn!(
                        device = self.device.name,
                        reason = refusal.message,
                        "stopping cast: its playback session is over"
                    );
                    self.show_error(Some("Playback was ended by the server.".into()));
                    self.handle.send(CastCommand::Stop);
                }
            }
        }
    }
}

fn now_playing(now: &NowPlaying, status: &CastStatus) -> NowPlaying {
    NowPlaying {
        position_ms: status.position_ms(),
        duration_ms: status.duration_ms.or(now.duration_ms),
        paused: status.phase == CastPhase::Paused,
        buffering: matches!(
            status.phase,
            CastPhase::Connecting | CastPhase::Loading | CastPhase::Buffering
        ),
        ..now.clone()
    }
}

pub(super) fn cast_target_id(device: &CastDevice) -> String {
    format!("cast-{}", device.id)
}

/// `None` when the server only listens to its own computer and the TV is elsewhere.
fn base_url(listen: SocketAddr, local: IpAddr) -> Option<String> {
    let host = if listen.ip().is_unspecified() {
        local
    } else if listen.ip().is_loopback() && !local.is_loopback() {
        return None;
    } else {
        listen.ip()
    };
    Some(format!("http://{}", SocketAddr::new(host, listen.port())))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(internal(error)))
}

fn internal(error: impl std::fmt::Display) -> Refusal {
    Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

#[allow(clippy::too_many_arguments)]
fn prepare_title(
    app: &App,
    device: &CastDevice,
    base: &str,
    load: u64,
    viewer: CastViewer,
    request: TitleRequest,
    taste: Option<TrackTaste>,
    drop_pending_subtitle: bool,
) -> Result<Title, Refusal> {
    let refused = |error: anyhow::Error| {
        debug!(%error, playable_ref = request.playable_ref, "cast was refused");
        Refusal::new(StatusCode::FORBIDDEN, "You can't play this title here.")
    };
    let actor = app
        .actor_for_active_session(viewer.session, false)
        .map_err(refused)?;
    let playable = app
        .player_playable(&actor, request.playable_ref.trim())
        .map_err(refused)?
        .ok_or_else(|| Refusal::new(StatusCode::NOT_FOUND, "This title isn't available."))?;

    let mut decide = PlaybackDecisionInput {
        media_id: playable.media_id.clone(),
        media_source_id: None,
        playback_profile: device.playback_profile(),
        selected_audio_track_index: request.audio,
        selected_subtitle_track_index: request.subtitle,
    };
    let mut decision = app.playback_decision(&actor, &decide).map_err(refused)?;
    // The tracks below are this file's, so stay on it.
    decide.media_source_id = decision.media_source.as_ref().map(|source| source.media_source_id);
    if let Some(taste) = taste {
        let audio = taste.audio(&decision.audio_tracks);
        let subtitle = taste.subtitle(&decision.subtitle_tracks);
        if audio.is_some() || subtitle.is_some() {
            decide.selected_audio_track_index = audio;
            decide.selected_subtitle_track_index = subtitle;
            decision = app.playback_decision(&actor, &decide).map_err(refused)?;
        }
    }
    if decision
        .reason_codes
        .contains(&PlaybackReasonCode::SubtitleArtifactPending)
    {
        if !drop_pending_subtitle {
            return Err(Refusal::new(
                StatusCode::CONFLICT,
                "These subtitles are still being prepared. Try again in a minute.",
            ));
        }
        decide.selected_subtitle_track_index = None;
        decision = app.playback_decision(&actor, &decide).map_err(refused)?;
    }
    if decision.recommended_method == PlaybackMethod::Unsupported {
        return Err(Refusal::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "{} can't play this title, and it can't be converted right now.",
                device.name
            ),
        ));
    }
    let action = app.http_action_context(false);
    let started = app
        .start_playback_with_action(
            &action,
            &actor,
            &StartPlaybackInput {
                decision_id: decision.id,
                start_position_ms: request.position_ms,
            },
        )
        .map_err(|error| {
            warn!(%error, device = device.name, "could not start a cast");
            Refusal::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "VOLT couldn't start this title. Try again.",
            )
        })?;

    let absolute = |path: &str| format!("{base}{path}");
    let (url, content_type) = match (
        &started.delivery.file_url,
        &started.delivery.master_manifest_url,
    ) {
        (Some(file), _) => (absolute(file), "video/mp4"),
        // The TV gets text subtitles separately, so they are left out of the playlist.
        (None, Some(playlist)) => (
            absolute(&format!("{playlist}?subtitles=off")),
            "application/vnd.apple.mpegurl",
        ),
        (None, None) => return Err(internal("the title has no stream address")),
    };
    let audio = started.session.selected_audio_track_index;
    let subtitle = started.session.selected_subtitle_track_index;
    let text_track = subtitle.and_then(|index| {
        let track = started
            .subtitle_tracks
            .iter()
            .find(|track| track.stream_index == index)?;
        Some(CastSubtitle {
            url: absolute(track.delivery_url.as_deref()?),
            name: subtitle_label(track),
            language: track.language.clone(),
        })
    });
    let image_url = playable.poster_url.as_deref().and_then(|poster| {
        if poster.starts_with("https://") || poster.starts_with("http://") {
            return Some(poster.to_string());
        }
        let asset = poster.strip_prefix("/artwork/cache/")?;
        Some(absolute(&format!(
            "/media/receivers/{}/artwork/{asset}",
            started.lease.id
        )))
    });
    // "Severance" over "Episode 2 · Half Loop", as on the TV's own apps.
    let (title, subtitle_line) = if playable.item_kind == PlaybackItemKind::Episode {
        let episode = [playable.subtitle.as_deref(), Some(&playable.display_title)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        (playable.title, Some(episode))
    } else {
        (playable.display_title, playable.subtitle)
    };
    let duration_ms = started.session.runtime_ms.or(playable.runtime_ms);
    let start_ms = started.session.position_ms;
    let audio_tracks = started
        .audio_tracks
        .iter()
        .map(|track| RemoteTrack {
            index: track.stream_index.into(),
            label: audio_label(track),
        })
        .collect();
    let subtitle_tracks = started
        .subtitle_tracks
        .iter()
        .map(|track| RemoteTrack {
            index: track.stream_index.into(),
            label: subtitle_label(track),
        })
        .collect();
    Ok(Title {
        load,
        viewer,
        playback: started.session.id,
        playable_ref: playable.playable_ref.clone(),
        autoplay_next: request.autoplay_next,
        audio,
        subtitle,
        media: CastMedia {
            load,
            url,
            content_type: content_type.into(),
            title: title.clone(),
            subtitle: subtitle_line.clone(),
            image_url,
            duration_ms,
            start_ms,
            text_track,
        },
        now: NowPlaying {
            item_id: playable.item_id,
            playable_ref: playable.playable_ref,
            title,
            subtitle: subtitle_line,
            artwork_url: playable.poster_url,
            position_ms: start_ms,
            duration_ms,
            audio_tracks,
            subtitle_tracks,
            audio_track: audio.map(Into::into),
            subtitle_track: subtitle.map(Into::into),
            has_next: playable.next_playable_ref.is_some(),
            has_previous: playable.previous_playable_ref.is_some(),
            ..NowPlaying::default()
        },
        next: playable.next_playable_ref,
        previous: playable.previous_playable_ref,
        audio_tracks: started.audio_tracks,
        subtitle_tracks: started.subtitle_tracks,
    })
}

fn audio_label(track: &PlaybackAudioTrackOption) -> String {
    let name = track_name(track.title.as_deref(), track.language.as_deref());
    match track.channels {
        Some(6) => format!("{name} · 5.1"),
        Some(8) => format!("{name} · 7.1"),
        _ => name,
    }
}

fn subtitle_label(track: &PlaybackSubtitleTrackOption) -> String {
    let mut name = track_name(track.title.as_deref(), track.language.as_deref());
    if track.is_forced && !name.to_lowercase().contains("forced") {
        name.push_str(" · Forced");
    }
    if track.is_sdh && !name.to_lowercase().contains("sdh") {
        name.push_str(" · SDH");
    }
    name
}

/// Apps turn the language code into a name in the viewer's own language.
fn track_name(title: Option<&str>, language: Option<&str>) -> String {
    [title, language]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or("Unknown")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tvs_get_an_address_they_can_reach() {
        let tv_side = "192.168.1.10".parse().unwrap();
        let local = "127.0.0.1".parse().unwrap();
        let url = |listen: &str, ip| base_url(listen.parse().unwrap(), ip);
        assert_eq!(
            url("0.0.0.0:7070", tv_side).as_deref(),
            Some("http://192.168.1.10:7070")
        );
        assert_eq!(
            url("10.0.0.2:80", tv_side).as_deref(),
            Some("http://10.0.0.2:80")
        );
        assert_eq!(url("127.0.0.1:7070", tv_side), None);
        assert!(url("127.0.0.1:7070", local).is_some());
    }
}
