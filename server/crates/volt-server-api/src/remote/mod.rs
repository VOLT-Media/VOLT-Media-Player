//! Playing on another screen, and controlling it from here.
//!
//! A *target* is either another Volt app signed in to the same account (a TV, a
//! computer, a phone) or a Chromecast the server found on its network. Volt apps
//! announce themselves and what they play over the `/socket` WebSocket; the server
//! drives Chromecasts itself (see [`casting`]). Both look the same to the app doing
//! the controlling.
//!
//! Commands reach Volt apps as the messages Jellyfin clients use (`Play`,
//! `Playstate`, `GeneralCommand`), so Jellyfin's own remote controls work with Volt
//! and the other way round.

pub(crate) mod casting;
mod command;
mod routes;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use volt_model::identity::ids::{SessionId, UserId};
use volt_server_core::App;
use volt_server_core::casting::{CastDirectory, CastSettings};

pub(crate) use command::{general_command, play_message, playstate_from_name, playstate_message};
pub(crate) use routes::{command_handler, play_handler, targets_handler};

use casting::Casts;

const MAX_TEXT_CHARS: usize = 300;
const MAX_TRACKS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TargetKind {
    Tv,
    Chromecast,
    Computer,
    Phone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteTrack {
    pub index: i64,
    pub label: String,
}

/// What a target is playing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NowPlaying {
    pub item_id: String,
    pub playable_ref: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub artwork_url: Option<String>,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub paused: bool,
    pub buffering: bool,
    /// The browser there wants one press on its own screen before it will play.
    pub action_required: bool,
    pub audio_tracks: Vec<RemoteTrack>,
    pub subtitle_tracks: Vec<RemoteTrack>,
    pub audio_track: Option<i64>,
    pub subtitle_track: Option<i64>,
    pub has_next: bool,
    pub has_previous: bool,
}

impl NowPlaying {
    /// Reports come from a client: keep them to a sane size.
    fn bounded(mut self) -> Self {
        for text in [&mut self.item_id, &mut self.playable_ref, &mut self.title] {
            truncate(text);
        }
        self.subtitle.as_mut().map(truncate);
        self.artwork_url = self
            .artwork_url
            .filter(|url| url.len() <= 2_048 && is_image_address(url));
        for tracks in [&mut self.audio_tracks, &mut self.subtitle_tracks] {
            tracks.truncate(MAX_TRACKS);
            tracks.iter_mut().for_each(|track| truncate(&mut track.label));
        }
        self
    }
}

fn truncate(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(MAX_TEXT_CHARS) {
        text.truncate(end);
    }
}

fn is_image_address(url: &str) -> bool {
    (url.starts_with('/') && !url.starts_with("//"))
        || url.starts_with("https://")
        || url.starts_with("http://")
}

/// `VoltPlayerState`: a Volt app saying what it is and what it plays.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerReport {
    kind: TargetKind,
    #[serde(default)]
    name: String,
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    playing: Option<NowPlaying>,
}

/// One connected Volt window. Two tabs of a browser share a session, so windows are
/// told apart by socket.
struct Player {
    session: SessionId,
    user: UserId,
    sender: UnboundedSender<String>,
    report: PlayerReport,
    reported_at: Instant,
}

struct Watcher {
    session: SessionId,
    user: UserId,
    sender: UnboundedSender<String>,
    at_home: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    pub id: String,
    pub kind: TargetKind,
    pub name: String,
    pub volume: Option<f64>,
    pub muted: bool,
    pub playing: Option<NowPlaying>,
    /// How old `playing` is, so the position can be counted forward.
    pub age_ms: u64,
    /// Chromecast only: connecting to it now.
    pub connecting: bool,
    /// Chromecast only: who else is watching something on it.
    pub busy_with: Option<String>,
    /// Chromecast only: why the last cast or track change failed.
    pub error: Option<String>,
    /// The arrows, typing and Back work there.
    pub navigable: bool,
}

/// Who is asking for targets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Viewer {
    pub user: UserId,
    pub session: Option<SessionId>,
    /// On the server's own network. Chromecasts are only for people at home.
    pub at_home: bool,
}

pub(crate) struct RemoteHub {
    app: Arc<App>,
    players: Mutex<HashMap<u64, Player>>,
    watchers: Mutex<HashMap<u64, Watcher>>,
    next_socket: AtomicU64,
    directory: CastDirectory,
    casts: Casts,
    /// Where the server accepts plain HTTP, which is what a Chromecast can load.
    listen: Option<SocketAddr>,
}

impl RemoteHub {
    pub(crate) fn new(
        app: Arc<App>,
        settings: CastSettings,
        listen: Option<SocketAddr>,
    ) -> Arc<Self> {
        Arc::new(Self {
            app,
            players: Mutex::default(),
            watchers: Mutex::default(),
            next_socket: AtomicU64::new(1),
            directory: CastDirectory::new(settings),
            casts: Casts::default(),
            listen,
        })
    }

    pub(crate) fn open_socket(
        self: &Arc<Self>,
        session: SessionId,
        user: UserId,
        peer: IpAddr,
        sender: UnboundedSender<String>,
    ) -> RemoteSocket {
        RemoteSocket {
            hub: self.clone(),
            id: self.next_socket.fetch_add(1, Ordering::Relaxed),
            session,
            user,
            at_home: is_home_network(peer),
            sender,
        }
    }

    /// Everything `viewer` can play on, except the app they are asking from.
    pub(crate) fn targets(self: &Arc<Self>, viewer: Viewer) -> Vec<Target> {
        let mut best: HashMap<SessionId, Target> = HashMap::new();
        {
            let players = self.players.lock();
            let mut windows = players
                .values()
                .filter(|player| {
                    player.user == viewer.user && Some(player.session) != viewer.session
                })
                .collect::<Vec<_>>();
            windows.sort_by_key(|player| window_rank(player));
            for player in windows {
                best.insert(player.session, player_target(player));
            }
        }
        let mut targets = best.into_values().collect::<Vec<_>>();
        if viewer.at_home {
            self.listen_for_chromecasts();
            targets.extend(self.cast_targets(viewer.user));
        }
        targets.sort_by(|a, b| {
            (a.kind, a.name.to_lowercase(), &a.id).cmp(&(b.kind, b.name.to_lowercase(), &b.id))
        });
        targets
    }

    fn listen_for_chromecasts(self: &Arc<Self>) {
        // The directory is part of the hub, so its callback must not keep it alive.
        let hub = Arc::downgrade(self);
        self.directory.listen(move || {
            if let Some(hub) = hub.upgrade() {
                hub.notify_all();
            }
        });
    }

    /// Whether a Volt app with an announced player is connected for `session`.
    pub(crate) fn player(&self, session: SessionId) -> Option<Target> {
        let players = self.players.lock();
        players
            .values()
            .filter(|player| player.session == session)
            .max_by_key(|player| window_rank(player))
            .map(player_target)
    }

    /// Delivers `message` to the window of `session` that plays, or was used last.
    /// `false` when no Volt app is connected there.
    pub(crate) fn send_to_player(&self, session: SessionId, message: &Value) -> bool {
        let players = self.players.lock();
        players
            .values()
            .filter(|player| player.session == session)
            .max_by_key(|player| window_rank(player))
            .is_some_and(|player| player.sender.send(message.to_string()).is_ok())
    }

    /// The controllable session behind a target id, if it belongs to `user`.
    fn player_session(&self, user: UserId, id: &str) -> Option<SessionId> {
        let session = id.strip_prefix("app-")?.parse::<SessionId>().ok()?;
        self.players
            .lock()
            .values()
            .any(|player| player.session == session && player.user == user)
            .then_some(session)
    }

    /// Tells everyone watching `user`'s targets that one changed.
    fn notify(self: &Arc<Self>, user: UserId) {
        self.push(|watcher| watcher.user == user);
    }

    fn notify_all(self: &Arc<Self>) {
        self.push(|_| true);
    }

    fn push(self: &Arc<Self>, wanted: impl Fn(&Watcher) -> bool) {
        let watchers = self
            .watchers
            .lock()
            .values()
            .filter(|watcher| wanted(watcher))
            .map(|watcher| (watcher.viewer(), watcher.sender.clone()))
            .collect::<Vec<_>>();
        for (viewer, sender) in watchers {
            let _ = sender.send(self.targets_message(viewer));
        }
    }

    fn targets_message(self: &Arc<Self>, viewer: Viewer) -> String {
        json!({
            "MessageType": "VoltRemoteTargets",
            "Data": { "targets": self.targets(viewer) },
        })
        .to_string()
    }
}

/// Playing windows first, then the one that reported last.
fn window_rank(player: &Player) -> (bool, Instant) {
    (player.report.playing.is_some(), player.reported_at)
}

fn player_target(player: &Player) -> Target {
    Target {
        id: format!("app-{}", player.session),
        kind: player.report.kind,
        name: player.report.name.clone(),
        volume: player.report.volume,
        muted: player.report.muted,
        playing: player.report.playing.clone(),
        age_ms: player.reported_at.elapsed().as_millis() as u64,
        connecting: false,
        busy_with: None,
        error: None,
        navigable: true,
    }
}

impl Watcher {
    fn viewer(&self) -> Viewer {
        Viewer {
            user: self.user,
            session: Some(self.session),
            at_home: self.at_home,
        }
    }
}

/// One `/socket` connection's share of the hub. Dropping it removes the window.
pub(crate) struct RemoteSocket {
    hub: Arc<RemoteHub>,
    id: u64,
    session: SessionId,
    user: UserId,
    at_home: bool,
    sender: UnboundedSender<String>,
}

impl RemoteSocket {
    pub(crate) fn receive(&self, message: &Value) {
        match message.get("MessageType").and_then(Value::as_str) {
            Some("VoltPlayerState") => {
                let Ok(mut report) =
                    serde_json::from_value::<PlayerReport>(message["Data"].clone())
                else {
                    return;
                };
                truncate(&mut report.name);
                report.volume = report.volume.map(|volume| volume.clamp(0.0, 1.0));
                report.playing = report.playing.map(NowPlaying::bounded);
                self.hub.players.lock().insert(
                    self.id,
                    Player {
                        session: self.session,
                        user: self.user,
                        sender: self.sender.clone(),
                        report,
                        reported_at: Instant::now(),
                    },
                );
                self.hub.notify(self.user);
            }
            Some("VoltRemoteWatch") => {
                let watcher = Watcher {
                    session: self.session,
                    user: self.user,
                    sender: self.sender.clone(),
                    at_home: self.at_home,
                };
                let viewer = watcher.viewer();
                self.hub.watchers.lock().insert(self.id, watcher);
                let _ = self.sender.send(self.hub.targets_message(viewer));
            }
            Some("VoltRemoteUnwatch") => {
                self.hub.watchers.lock().remove(&self.id);
            }
            _ => {}
        }
    }
}

impl Drop for RemoteSocket {
    fn drop(&mut self) {
        self.hub.watchers.lock().remove(&self.id);
        let removed = self.hub.players.lock().remove(&self.id);
        if removed.is_some() {
            self.hub.notify(self.user);
        }
    }
}

/// Loopback and private ranges. A reverse proxy's callers have already been given
/// their real address by the time this is asked.
pub(crate) fn is_home_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_home_network(IpAddr::V4(ip)),
            None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}
