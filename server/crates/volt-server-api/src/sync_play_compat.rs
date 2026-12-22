//! Jellyfin-compatible SyncPlay ("watch together").
//!
//! Groups live in memory. Each member is a signed-in session; group updates and
//! playback commands reach members over the Jellyfin `/socket` WebSocket
//! (`SyncPlayGroupUpdate` and `SyncPlayCommand` messages), exactly as Jellyfin
//! clients expect. Playback commands carry a `When` timestamp a little in the
//! future so every member starts, pauses and seeks together.
//!
//! The state machine is a simplified Jellyfin one: Idle -> Waiting (queue set,
//! members loading or buffering) -> Playing / Paused. While anyone buffers the
//! group waits, then everyone resumes together.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, OriginalUri, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;
use volt_model::identity::ids::{SessionId, UserId};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

/// Delay before a scheduled play so every member can act on it in time.
const START_DELAY_MS: i64 = 750;
const TICKS_PER_MS: i64 = 10_000;
/// How long a member whose connection dropped keeps their place. Long enough to
/// reload the page or change network, short enough that a closed app is gone.
const ABSENCE_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupState {
    Idle,
    Waiting,
    Paused,
    Playing,
}

impl GroupState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Waiting => "Waiting",
            Self::Paused => "Paused",
            Self::Playing => "Playing",
        }
    }
}

#[derive(Debug, Clone)]
struct Member {
    user_name: String,
    buffering: bool,
    /// When its connection dropped. The others do not wait for it.
    away_since: Option<tokio::time::Instant>,
}

impl Member {
    fn holds_group(&self) -> bool {
        self.buffering && self.away_since.is_none()
    }
}

#[derive(Debug, Clone)]
struct QueueItem {
    item_id: String,
    playlist_item_id: String,
}

#[derive(Debug, Clone)]
struct Group {
    id: String,
    name: String,
    state: GroupState,
    members: HashMap<SessionId, Member>,
    queue: Vec<QueueItem>,
    playing_index: Option<usize>,
    /// Position when paused / waiting, or at `playing_since` while playing.
    position_ticks: i64,
    playing_since: Option<DateTime<Utc>>,
    /// Play again once nobody is buffering.
    resume_when_ready: bool,
    shuffle_mode: String,
    repeat_mode: String,
    last_updated: DateTime<Utc>,
}

impl Group {
    fn position_at(&self, now: DateTime<Utc>) -> i64 {
        match (self.state, self.playing_since) {
            (GroupState::Playing, Some(since)) => {
                self.position_ticks + (now - since).num_milliseconds().max(0) * TICKS_PER_MS
            }
            _ => self.position_ticks,
        }
    }

    fn info(&self) -> Value {
        json!({
            "GroupId": self.id,
            "GroupName": self.name,
            "State": self.state.as_str(),
            "Participants": self.members.values().map(|m| m.user_name.clone()).collect::<Vec<_>>(),
            "LastUpdatedAt": timestamp(self.last_updated),
        })
    }

    fn item_ids(&self) -> Vec<String> {
        self.queue.iter().map(|item| item.item_id.clone()).collect()
    }

    fn playing_item_id(&self) -> String {
        self.playing_index
            .and_then(|index| self.queue.get(index))
            .map(|item| item.playlist_item_id.clone())
            .unwrap_or_default()
    }
}

/// Live sockets per session, and the SyncPlay groups.
#[derive(Default)]
pub(crate) struct SyncPlayHub {
    inner: Mutex<HubState>,
}

#[derive(Default)]
struct HubState {
    groups: HashMap<String, Group>,
    membership: HashMap<SessionId, String>,
    sockets: HashMap<SessionId, Vec<UnboundedSender<String>>>,
}

/// What a request needs sent after the lock is released.
type Outbox = Vec<(SessionId, String)>;

impl SyncPlayHub {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn register_socket(&self, session: SessionId, sender: UnboundedSender<String>) {
        self.inner
            .lock()
            .sockets
            .entry(session)
            .or_default()
            .push(sender);
    }

    /// Call once a socket is open. A member whose connection had dropped, or who
    /// reloaded the page, gets the group back and catches up with it.
    fn rejoin(&self, session: SessionId, playable_ref: &dyn Fn(&str) -> Option<String>) {
        let returning = {
            let mut inner = self.inner.lock();
            inner.group_of(session).and_then(|group| {
                let member = group
                    .members
                    .get(&session)
                    .filter(|member| member.away_since.is_some())?;
                Some((member.user_name.clone(), group.id.clone()))
            })
        };
        if let Some((user_name, group_id)) = returning {
            let body = json!({ "GroupId": group_id });
            let _ = self.handle(session, &user_name, "Join", &body, playable_ref);
        }
    }

    pub(crate) fn prune_sockets(&self, session: SessionId) {
        let mut inner = self.inner.lock();
        if let Some(senders) = inner.sockets.get_mut(&session) {
            senders.retain(|sender| !sender.is_closed());
            if senders.is_empty() {
                inner.sockets.remove(&session);
            }
        }
    }

    /// Call after a socket closed. The group carries on without a member who has
    /// no connection left, and drops them unless they return in time.
    pub(crate) fn socket_closed(self: &Arc<Self>, session: SessionId) {
        self.prune_sockets(session);
        let since = tokio::time::Instant::now();
        if !self.set_away(session, since) {
            return;
        }
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(ABSENCE_LIMIT).await;
            hub.remove_absent(session, since);
        });
    }

    /// `false` when the session is in no group, or still has a connection.
    fn set_away(&self, session: SessionId, since: tokio::time::Instant) -> bool {
        let mut outbox = Outbox::new();
        {
            let mut inner = self.inner.lock();
            if inner.sockets.contains_key(&session) {
                return false;
            }
            let Some(group) = inner.group_of(session) else {
                return false;
            };
            if let Some(member) = group.members.get_mut(&session) {
                member.away_since = Some(since);
            }
            settle(group, Utc::now(), &mut outbox);
        }
        self.deliver(outbox);
        true
    }

    /// Only for the absence that began at `since`: a later one has its own timer.
    fn remove_absent(&self, session: SessionId, since: tokio::time::Instant) {
        let mut outbox = Outbox::new();
        {
            let mut inner = self.inner.lock();
            let still_away = inner
                .group_of(session)
                .and_then(|group| group.members.get(&session))
                .is_some_and(|member| member.away_since == Some(since));
            if still_away {
                inner.leave(session, Utc::now(), &mut outbox);
            }
        }
        self.deliver(outbox);
    }

    /// The other members of the caller's group.
    fn others(&self, session: SessionId) -> Vec<SessionId> {
        let mut inner = self.inner.lock();
        inner
            .group_of(session)
            .map(|group| {
                group
                    .members
                    .keys()
                    .copied()
                    .filter(|member| *member != session)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Takes a member out because the group moved on to something they may not see.
    fn deny(&self, session: SessionId) {
        let mut outbox = Outbox::new();
        {
            let mut inner = self.inner.lock();
            let group_id = inner.membership.get(&session).cloned().unwrap_or_default();
            inner.leave(session, Utc::now(), &mut outbox);
            outbox.push((session, access_denied(&group_id)));
        }
        self.deliver(outbox);
    }

    /// Sends `message` to every socket of a session that isn't a Volt window, such as
    /// a Jellyfin app. `false` when there is none.
    pub(crate) fn send_to_session(&self, session: SessionId, message: &Value) -> bool {
        let inner = self.inner.lock();
        let Some(senders) = inner.sockets.get(&session) else {
            return false;
        };
        let message = message.to_string();
        senders
            .iter()
            .filter(|sender| sender.send(message.clone()).is_ok())
            .count()
            > 0
    }

    fn deliver(&self, outbox: Outbox) {
        let inner = self.inner.lock();
        for (session, message) in outbox {
            if let Some(senders) = inner.sockets.get(&session) {
                for sender in senders {
                    let _ = sender.send(message.clone());
                }
            }
        }
    }

    /// Every group with the items in its queue, for the caller to filter.
    fn groups(&self) -> Vec<(Value, Vec<String>)> {
        let inner = self.inner.lock();
        let mut groups = inner.groups.values().collect::<Vec<_>>();
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        groups
            .into_iter()
            .map(|group| (group.info(), group.item_ids()))
            .collect()
    }

    fn group(&self, id: &str) -> Option<(Value, Vec<String>)> {
        let inner = self.inner.lock();
        let group = inner.groups.get(id)?;
        Some((group.info(), group.item_ids()))
    }

    /// Runs one SyncPlay request for `session`. `Err` is the HTTP status.
    fn handle(
        &self,
        session: SessionId,
        user_name: &str,
        command: &str,
        body: &Value,
        playable_ref: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Value>, StatusCode> {
        let now = Utc::now();
        let mut outbox = Outbox::new();
        let response = {
            let mut inner = self.inner.lock();
            let result = inner.apply(
                session,
                user_name,
                command,
                body,
                now,
                playable_ref,
                &mut outbox,
            );
            result?
        };
        self.deliver(outbox);
        Ok(response)
    }
}

fn str_field<'a>(body: &'a Value, name: &str) -> Option<&'a str> {
    body.get(name)
        .or_else(|| body.get(lower_first(name).as_str()))
        .and_then(Value::as_str)
}

fn i64_field(body: &Value, name: &str) -> Option<i64> {
    body.get(name)
        .or_else(|| body.get(lower_first(name).as_str()))
        .and_then(Value::as_i64)
}

fn bool_field(body: &Value, name: &str) -> Option<bool> {
    body.get(name)
        .or_else(|| body.get(lower_first(name).as_str()))
        .and_then(Value::as_bool)
}

fn array_field<'a>(body: &'a Value, name: &str) -> Vec<&'a str> {
    body.get(name)
        .or_else(|| body.get(lower_first(name).as_str()))
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn owned(values: Vec<&str>) -> Vec<String> {
    values.into_iter().map(str::to_string).collect()
}

fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_ascii_lowercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

fn timestamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn group_update(group_id: &str, kind: &str, data: Value) -> String {
    json!({
        "MessageType": "SyncPlayGroupUpdate",
        "MessageId": uuid::Uuid::new_v4().simple().to_string(),
        "Data": { "GroupId": group_id, "Type": kind, "Data": data },
    })
    .to_string()
}

fn access_denied(group_id: &str) -> String {
    group_update(
        group_id,
        "LibraryAccessDenied",
        Value::String(String::new()),
    )
}

impl HubState {
    fn group_of(&mut self, session: SessionId) -> Option<&mut Group> {
        let group_id = self.membership.get(&session)?;
        self.groups.get_mut(group_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        session: SessionId,
        user_name: &str,
        command: &str,
        body: &Value,
        now: DateTime<Utc>,
        playable_ref: &dyn Fn(&str) -> Option<String>,
        outbox: &mut Outbox,
    ) -> Result<Option<Value>, StatusCode> {
        match command {
            "New" => {
                self.leave(session, now, outbox);
                let name = str_field(body, "GroupName").unwrap_or_default().trim();
                if name.chars().count() > 200 {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let id = uuid::Uuid::new_v4().to_string();
                let name = if name.is_empty() {
                    format!("{user_name}'s group")
                } else {
                    name.to_string()
                };
                let mut group = Group {
                    id: id.clone(),
                    name,
                    state: GroupState::Idle,
                    members: HashMap::new(),
                    queue: Vec::new(),
                    playing_index: None,
                    position_ticks: 0,
                    playing_since: None,
                    resume_when_ready: false,
                    shuffle_mode: "Sorted".into(),
                    repeat_mode: "RepeatNone".into(),
                    last_updated: now,
                };
                group.members.insert(
                    session,
                    Member {
                        user_name: user_name.into(),
                        buffering: false,
                        away_since: None,
                    },
                );
                let info = group.info();
                outbox.push((session, group_update(&id, "GroupJoined", info.clone())));
                self.membership.insert(session, id.clone());
                self.groups.insert(id, group);
                return Ok(Some(info));
            }
            "Join" => {
                let Some(group_id) = str_field(body, "GroupId").map(str::to_string) else {
                    return Err(StatusCode::BAD_REQUEST);
                };
                if !self.groups.contains_key(&group_id) {
                    outbox.push((
                        session,
                        group_update(&group_id, "GroupDoesNotExist", Value::String(String::new())),
                    ));
                    return Err(StatusCode::NOT_FOUND);
                }
                if self.membership.get(&session) != Some(&group_id) {
                    self.leave(session, now, outbox);
                }
                let group = self.groups.get_mut(&group_id).expect("checked");
                let others = group
                    .members
                    .keys()
                    .copied()
                    .filter(|s| *s != session)
                    .collect::<Vec<_>>();
                // While something plays, everyone holds for a newcomer until their
                // player has reached the same moment.
                let playing = group.state == GroupState::Playing;
                let returning = group.members.contains_key(&session);
                if playing {
                    hold(group, now);
                }
                group.members.insert(
                    session,
                    Member {
                        user_name: user_name.into(),
                        buffering: playing || group.state == GroupState::Waiting,
                        away_since: None,
                    },
                );
                group.last_updated = now;
                self.membership.insert(session, group_id.clone());
                outbox.push((
                    session,
                    group_update(&group_id, "GroupJoined", group.info()),
                ));
                for other in others {
                    if !returning {
                        outbox.push((
                            other,
                            group_update(&group_id, "UserJoined", Value::String(user_name.into())),
                        ));
                    }
                    if playing {
                        outbox.push((other, command_message(group, "Pause", now)));
                        outbox.push((other, state_update(group, "Buffer")));
                    }
                }
                if !group.queue.is_empty() {
                    outbox.push((session, play_queue(group, "NewPlaylist", playable_ref)));
                    outbox.push((session, command_message(group, "Pause", now)));
                    outbox.push((session, state_update(group, "Buffer")));
                }
                return Ok(None);
            }
            "Leave" => {
                self.leave(session, now, outbox);
                return Ok(None);
            }
            _ => {}
        }

        let Some(group_id) = self.membership.get(&session).cloned() else {
            outbox.push((
                session,
                group_update("", "NotInGroup", Value::String(String::new())),
            ));
            return Ok(None);
        };
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(None);
        };
        let members = group.members.keys().copied().collect::<Vec<_>>();
        let broadcast = |outbox: &mut Outbox, message: String| {
            for member in &members {
                outbox.push((*member, message.clone()));
            }
        };
        group.last_updated = now;
        match command {
            "SetNewQueue" => {
                let ids = array_field(body, "PlayingQueue");
                if ids.is_empty() {
                    return Err(StatusCode::BAD_REQUEST);
                }
                group.queue = ids
                    .into_iter()
                    .map(|id| QueueItem {
                        item_id: id.into(),
                        playlist_item_id: uuid::Uuid::new_v4().simple().to_string(),
                    })
                    .collect();
                let index = i64_field(body, "PlayingItemPosition").unwrap_or(0).max(0) as usize;
                group.playing_index = Some(index.min(group.queue.len() - 1));
                group.position_ticks = i64_field(body, "StartPositionTicks").unwrap_or(0).max(0);
                start_waiting(group, true);
                broadcast(outbox, play_queue(group, "NewPlaylist", playable_ref));
                broadcast(outbox, state_update(group, "SetNewQueue"));
            }
            "Queue" => {
                let ids = array_field(body, "ItemIds");
                if ids.is_empty() {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let items = ids.into_iter().map(|id| QueueItem {
                    item_id: id.into(),
                    playlist_item_id: uuid::Uuid::new_v4().simple().to_string(),
                });
                if str_field(body, "Mode") == Some("QueueNext") {
                    let at = group.playing_index.map_or(0, |i| i + 1);
                    group.queue.splice(at..at, items);
                } else {
                    group.queue.extend(items);
                }
                if group.playing_index.is_none() {
                    group.playing_index = Some(0);
                }
                broadcast(outbox, play_queue(group, "Queue", playable_ref));
            }
            "SetPlaylistItem" | "NextItem" | "PreviousItem" => {
                let current = group.playing_index.unwrap_or(0);
                let target = match command {
                    "SetPlaylistItem" => {
                        let id =
                            str_field(body, "PlaylistItemId").ok_or(StatusCode::BAD_REQUEST)?;
                        group
                            .queue
                            .iter()
                            .position(|item| item.playlist_item_id == id)
                            .ok_or(StatusCode::NOT_FOUND)?
                    }
                    "NextItem" if current + 1 < group.queue.len() => current + 1,
                    "NextItem" if group.repeat_mode == "RepeatAll" && !group.queue.is_empty() => 0,
                    "PreviousItem" if current > 0 => current - 1,
                    _ => return Ok(None),
                };
                group.playing_index = Some(target);
                group.position_ticks = 0;
                start_waiting(group, true);
                broadcast(outbox, play_queue(group, command, playable_ref));
            }
            "RemoveFromPlaylist" => {
                let ids = array_field(body, "PlaylistItemIds");
                let playing = group.playing_item_id();
                if bool_field(body, "ClearPlaylist").unwrap_or(false) {
                    group.queue.clear();
                } else {
                    group
                        .queue
                        .retain(|item| !ids.contains(&item.playlist_item_id.as_str()));
                }
                group.playing_index = group
                    .queue
                    .iter()
                    .position(|item| item.playlist_item_id == playing)
                    .or((!group.queue.is_empty()).then_some(0));
                broadcast(outbox, play_queue(group, "RemoveItems", playable_ref));
            }
            "MovePlaylistItem" => {
                let id = str_field(body, "PlaylistItemId").ok_or(StatusCode::BAD_REQUEST)?;
                let to = i64_field(body, "NewIndex")
                    .ok_or(StatusCode::BAD_REQUEST)?
                    .max(0) as usize;
                let playing = group.playing_item_id();
                if let Some(from) = group
                    .queue
                    .iter()
                    .position(|item| item.playlist_item_id == id)
                {
                    let item = group.queue.remove(from);
                    group.queue.insert(to.min(group.queue.len()), item);
                }
                group.playing_index = group
                    .queue
                    .iter()
                    .position(|item| item.playlist_item_id == playing);
                broadcast(outbox, play_queue(group, "MoveItem", playable_ref));
            }
            "SetRepeatMode" => {
                group.repeat_mode = str_field(body, "Mode").unwrap_or("RepeatNone").into();
                broadcast(outbox, play_queue(group, "RepeatMode", playable_ref));
            }
            "SetShuffleMode" => {
                group.shuffle_mode = str_field(body, "Mode").unwrap_or("Sorted").into();
                broadcast(outbox, play_queue(group, "ShuffleMode", playable_ref));
            }
            "Unpause" => {
                if group.queue.is_empty() {
                    return Ok(None);
                }
                if group.members.values().any(Member::holds_group) {
                    group.resume_when_ready = true;
                    group.state = GroupState::Waiting;
                    broadcast(outbox, state_update(group, "Unpause"));
                } else {
                    play(group, now);
                    broadcast(outbox, command_message(group, "Unpause", now));
                    broadcast(outbox, state_update(group, "Unpause"));
                }
            }
            "Pause" => {
                group.position_ticks = group.position_at(now);
                group.state = GroupState::Paused;
                group.playing_since = None;
                group.resume_when_ready = false;
                broadcast(outbox, command_message(group, "Pause", now));
                broadcast(outbox, state_update(group, "Pause"));
            }
            "Stop" => {
                group.state = GroupState::Idle;
                group.position_ticks = 0;
                group.playing_since = None;
                group.resume_when_ready = false;
                broadcast(outbox, command_message(group, "Stop", now));
                broadcast(outbox, state_update(group, "Stop"));
            }
            "Seek" => {
                let ticks = i64_field(body, "PositionTicks")
                    .ok_or(StatusCode::BAD_REQUEST)?
                    .max(0);
                let was_playing = group.state == GroupState::Playing || group.resume_when_ready;
                group.position_ticks = ticks;
                start_waiting(group, was_playing);
                broadcast(outbox, command_message(group, "Seek", now));
                broadcast(outbox, state_update(group, "Seek"));
            }
            "Buffering" => {
                if let Some(member) = group.members.get_mut(&session) {
                    member.buffering = true;
                }
                if group.state == GroupState::Playing {
                    // Everyone holds at the group position until this member catches up.
                    hold(group, now);
                    broadcast(outbox, command_message(group, "Pause", now));
                    broadcast(outbox, state_update(group, "Buffer"));
                }
            }
            "Ready" => {
                if let Some(member) = group.members.get_mut(&session) {
                    member.buffering = false;
                }
                settle(group, now, outbox);
            }
            "SetIgnoreWait" => {
                if bool_field(body, "IgnoreWait").unwrap_or(false)
                    && let Some(member) = group.members.get_mut(&session)
                {
                    member.buffering = false;
                }
                settle(group, now, outbox);
            }
            "Ping" => {}
            _ => return Err(StatusCode::NOT_FOUND),
        }
        Ok(None)
    }

    fn leave(&mut self, session: SessionId, now: DateTime<Utc>, outbox: &mut Outbox) {
        let Some(group_id) = self.membership.remove(&session) else {
            return;
        };
        outbox.push((
            session,
            group_update(&group_id, "GroupLeft", Value::String(group_id.clone())),
        ));
        let Some(group) = self.groups.get_mut(&group_id) else {
            return;
        };
        let Some(member) = group.members.remove(&session) else {
            return;
        };
        if group.members.is_empty() {
            self.groups.remove(&group_id);
            return;
        }
        for other in group.members.keys() {
            outbox.push((
                *other,
                group_update(
                    &group_id,
                    "UserLeft",
                    Value::String(member.user_name.clone()),
                ),
            ));
        }
        // They may have been the one everybody was waiting for.
        settle(group, now, outbox);
    }
}

/// Stops at the current moment until every member is ready, then plays on.
fn hold(group: &mut Group, now: DateTime<Utc>) {
    group.position_ticks = group.position_at(now);
    group.playing_since = None;
    group.state = GroupState::Waiting;
    group.resume_when_ready = true;
}

/// Ends the wait once nobody holds the group up.
fn settle(group: &mut Group, now: DateTime<Utc>, outbox: &mut Outbox) {
    if group.state != GroupState::Waiting || group.members.values().any(Member::holds_group) {
        return;
    }
    let mut messages = Vec::new();
    if group.resume_when_ready {
        play(group, now);
        messages.push(command_message(group, "Unpause", now));
    } else {
        group.state = GroupState::Paused;
    }
    messages.push(state_update(group, "Ready"));
    for member in group.members.keys() {
        for message in &messages {
            outbox.push((*member, message.clone()));
        }
    }
}

fn start_waiting(group: &mut Group, resume: bool) {
    group.state = GroupState::Waiting;
    group.playing_since = None;
    group.resume_when_ready = resume;
    for member in group.members.values_mut() {
        member.buffering = true;
    }
}

fn play(group: &mut Group, now: DateTime<Utc>) {
    group.state = GroupState::Playing;
    group.resume_when_ready = false;
    group.playing_since = Some(now + Duration::milliseconds(START_DELAY_MS));
}

fn command_message(group: &Group, command: &str, now: DateTime<Utc>) -> String {
    let when = group
        .playing_since
        .filter(|_| command == "Unpause")
        .unwrap_or(now);
    json!({
        "MessageType": "SyncPlayCommand",
        "MessageId": uuid::Uuid::new_v4().simple().to_string(),
        "Data": {
            "GroupId": group.id,
            "PlaylistItemId": group.playing_item_id(),
            "When": timestamp(when),
            "PositionTicks": group.position_ticks,
            "Command": command,
            "EmittedAt": timestamp(now),
        },
    })
    .to_string()
}

fn state_update(group: &Group, reason: &str) -> String {
    group_update(
        &group.id,
        "StateUpdate",
        json!({ "State": group.state.as_str(), "Reason": reason }),
    )
}

fn play_queue(
    group: &Group,
    reason: &str,
    playable_ref: &dyn Fn(&str) -> Option<String>,
) -> String {
    let playlist = group
        .queue
        .iter()
        .map(|item| {
            json!({
                "ItemId": item.item_id,
                "PlaylistItemId": item.playlist_item_id,
                // Volt web client extension: where to navigate for this item.
                "VoltPlayableRef": playable_ref(&item.item_id),
            })
        })
        .collect::<Vec<_>>();
    group_update(
        &group.id,
        "PlayQueue",
        json!({
            "Reason": reason,
            "LastUpdate": timestamp(group.last_updated),
            "Playlist": playlist,
            "PlayingItemIndex": group.playing_index.map_or(-1, |i| i as i64),
            "StartPositionTicks": group.position_ticks,
            "IsPlaying": group.state == GroupState::Playing || group.resume_when_ready,
            "ShuffleMode": group.shuffle_mode,
            "RepeatMode": group.repeat_mode,
        }),
    )
}

// ---- HTTP handlers ---------------------------------------------------------

struct Caller {
    actor: ActorContext,
    session: SessionId,
    user: UserId,
    user_name: String,
}

fn caller(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> Result<Caller, Response> {
    let actor: ActorContext = request_actor(&state.app, headers, is_away_from_home(peer_addr))?;
    match (actor.user.as_ref(), actor.session_id()) {
        (Some(user), Some(session)) => Ok(Caller {
            actor: actor.clone(),
            session,
            user: user.id,
            user_name: if user.display_name.trim().is_empty() {
                user.username.clone()
            } else {
                user.display_name.clone()
            },
        }),
        _ => Err(StatusCode::UNAUTHORIZED.into_response()),
    }
}

/// A group is named after what it watches, so it only shows to people who may
/// watch that themselves.
fn may_watch(state: &ApiState, actor: &ActorContext, user: UserId, item_ids: &[String]) -> bool {
    let mut checked = std::collections::HashSet::new();
    item_ids
        .iter()
        .filter(|id| checked.insert(id.as_str()))
        .all(|id| crate::items_compat::ensure_item_visible(state, actor, user, id).is_ok())
}

pub(crate) async fn groups_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    match caller(&state, &headers, peer_addr) {
        Ok(caller) => {
            let groups = state
                .sync_play
                .groups()
                .into_iter()
                .filter(|(_, items)| may_watch(&state, &caller.actor, caller.user, items))
                .map(|(info, _)| info)
                .collect::<Vec<_>>();
            (StatusCode::OK, Json(groups)).into_response()
        }
        Err(response) => response,
    }
}

pub(crate) async fn group_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(group_id): AxumPath<String>,
) -> Response {
    let caller = match caller(&state, &headers, peer_addr) {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(group_id) = uuid::Uuid::parse_str(group_id.as_str()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match state.sync_play.group(&group_id.to_string()) {
        Some((info, items)) if may_watch(&state, &caller.actor, caller.user, &items) => {
            (StatusCode::OK, Json(info)).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn new_group_handler(
    state: State<ApiState>,
    headers: HeaderMap,
    connect: ConnectInfo<SocketAddr>,
    uri: OriginalUri,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    command_handler(state, headers, connect, uri, body).await
}

pub(crate) async fn body_required_command_handler(
    state: State<ApiState>,
    headers: HeaderMap,
    connect: ConnectInfo<SocketAddr>,
    uri: OriginalUri,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    command_handler(state, headers, connect, uri, body).await
}

/// Every `POST /SyncPlay/{Command}`; the command is the last path segment.
pub(crate) async fn command_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    OriginalUri(uri): OriginalUri,
    body: Bytes,
) -> Response {
    let caller = match caller(&state, &headers, peer_addr) {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let body: Value = if body.is_empty() {
        Value::Object(Default::default())
    } else {
        match serde_json::from_slice(&body) {
            Ok(body) => body,
            Err(error) => {
                warn!(%error, "failed to parse jellyfin-compatible sync play body");
                return StatusCode::BAD_REQUEST.into_response();
            }
        }
    };
    let command = uri
        .path()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string();
    // Joining, or adding something to watch, needs access to it.
    let wanted = match command.as_str() {
        "Join" => str_field(&body, "GroupId")
            .and_then(|id| state.sync_play.group(id))
            .map(|(_, items)| items)
            .unwrap_or_default(),
        "SetNewQueue" => owned(array_field(&body, "PlayingQueue")),
        "Queue" => owned(array_field(&body, "ItemIds")),
        _ => Vec::new(),
    };
    if !may_watch(&state, &caller.actor, caller.user, &wanted) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if command != "Join" && !wanted.is_empty() {
        for member in state.sync_play.others(caller.session) {
            let allowed = state
                .app
                .actor_for_active_session(member, false)
                .is_ok_and(|actor| {
                    actor
                        .user_id()
                        .is_some_and(|user| may_watch(&state, &actor, user, &wanted))
                });
            if !allowed {
                state.sync_play.deny(member);
            }
        }
    }
    let app = state.app.clone();
    let playable_ref = move |item_id: &str| app.playable_ref_for_item_id(item_id);
    match state.sync_play.handle(
        caller.session,
        &caller.user_name,
        &command,
        &body,
        &playable_ref,
    ) {
        Ok(Some(info)) => (StatusCode::OK, Json(info)).into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(status) => status.into_response(),
    }
}

// ---- Jellyfin /socket ------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SocketQuery {
    #[serde(default, alias = "deviceId")]
    #[allow(dead_code)]
    device_id: Option<String>,
}

/// Clients are told to send a keep-alive every 60 seconds at most. A window that
/// has been silent for longer is gone, even if the network never said so.
const SOCKET_SILENCE_LIMIT: std::time::Duration = std::time::Duration::from_secs(90);

/// `GET /socket?api_key=…`: the Jellyfin WebSocket. It carries SyncPlay, remote
/// control (see `crate::remote`) and keep-alives.
pub(crate) async fn socket_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    axum::extract::Query(_query): axum::extract::Query<SocketQuery>,
    upgrade: axum::extract::WebSocketUpgrade,
) -> Response {
    use async_graphql::futures_util::{SinkExt, StreamExt};
    use axum::extract::ws::Message;

    let caller = match caller(&state, &headers, peer_addr) {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let hub = state.sync_play.clone();
    let app = state.app.clone();
    let remote_hub = state.remote.clone();
    upgrade.on_upgrade(move |socket| async move {
        let (mut sink, mut stream) = socket.split();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<String>();
        hub.register_socket(caller.session, sender.clone());
        hub.rejoin(caller.session, &|item_id: &str| {
            app.playable_ref_for_item_id(item_id)
        });
        let _ = sender.send(json!({ "MessageType": "ForceKeepAlive", "Data": 60 }).to_string());
        let remote = remote_hub.open_socket(
            caller.session,
            caller.user,
            peer_addr.ip(),
            sender.clone(),
        );
        let writer = tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                if sink.send(Message::Text(message.into())).await.is_err() {
                    break;
                }
            }
        });
        while let Some(Ok(message)) = tokio::select! {
            message = tokio::time::timeout(SOCKET_SILENCE_LIMIT, stream.next()) => message.ok().flatten(),
            _ = app.restart_requested() => None,
        } {
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                    if value.get("MessageType").and_then(Value::as_str) == Some("KeepAlive") {
                        // The socket outlives the request that was authorized.
                        let request_is_remote = is_away_from_home(peer_addr);
                        if app
                            .actor_for_active_session(caller.session, request_is_remote)
                            .is_err()
                        {
                            break;
                        }
                        let _ = sender.send(json!({ "MessageType": "KeepAlive" }).to_string());
                    } else {
                        remote.receive(&value);
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        drop(remote);
        drop(sender);
        writer.abort();
        // Wait for the task to let go of its receiver: until then the connection
        // still looks open.
        let _ = writer.await;
        hub.socket_closed(caller.session);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> SessionId {
        SessionId::new()
    }

    fn handle(
        hub: &SyncPlayHub,
        s: SessionId,
        command: &str,
        body: Value,
    ) -> Result<Option<Value>, StatusCode> {
        hub.handle(s, "user", command, &body, &|id: &str| {
            Some(format!("movie:{id}"))
        })
    }

    fn messages(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(message) = rx.try_recv() {
            out.push(serde_json::from_str(&message).unwrap());
        }
        out
    }

    #[test]
    fn members_start_together_after_everyone_is_ready() {
        let hub = SyncPlayHub::default();
        let (a, b) = (session(), session());
        let (ta, mut ra) = tokio::sync::mpsc::unbounded_channel();
        let (tb, mut rb) = tokio::sync::mpsc::unbounded_channel();
        hub.register_socket(a, ta);
        hub.register_socket(b, tb);

        let info = handle(&hub, a, "New", json!({"GroupName": "Movie night"}))
            .unwrap()
            .unwrap();
        let group_id = info["GroupId"].as_str().unwrap().to_string();
        assert_eq!(hub.groups().len(), 1);
        handle(&hub, b, "Join", json!({"GroupId": group_id})).unwrap();
        assert!(
            messages(&mut ra)
                .iter()
                .any(|m| m["Data"]["Type"] == "UserJoined")
        );
        assert!(
            messages(&mut rb)
                .iter()
                .any(|m| m["Data"]["Type"] == "GroupJoined")
        );

        handle(
            &hub,
            a,
            "SetNewQueue",
            json!({"PlayingQueue": ["item-1"], "StartPositionTicks": 0}),
        )
        .unwrap();
        let queue = messages(&mut rb);
        let update = queue
            .iter()
            .find(|m| m["Data"]["Type"] == "PlayQueue")
            .unwrap();
        assert_eq!(
            update["Data"]["Data"]["Playlist"][0]["VoltPlayableRef"],
            "movie:item-1"
        );

        // Waiting until both are ready, then one Unpause for both.
        handle(&hub, a, "Ready", json!({})).unwrap();
        assert!(
            !messages(&mut ra)
                .iter()
                .any(|m| m["MessageType"] == "SyncPlayCommand")
        );
        handle(&hub, b, "Ready", json!({})).unwrap();
        let commands = messages(&mut rb);
        let unpause = commands
            .iter()
            .find(|m| m["MessageType"] == "SyncPlayCommand")
            .unwrap();
        assert_eq!(unpause["Data"]["Command"], "Unpause");
        assert!(
            messages(&mut ra)
                .iter()
                .any(|m| m["Data"]["Command"] == "Unpause")
        );

        handle(&hub, b, "Seek", json!({"PositionTicks": 600_000_000})).unwrap();
        let seek = messages(&mut ra);
        let seek = seek
            .iter()
            .find(|m| m["MessageType"] == "SyncPlayCommand")
            .unwrap();
        assert_eq!(seek["Data"]["Command"], "Seek");
        assert_eq!(seek["Data"]["PositionTicks"], 600_000_000);

        handle(&hub, a, "Leave", json!({})).unwrap();
        assert!(
            messages(&mut rb)
                .iter()
                .any(|m| m["Data"]["Type"] == "UserLeft")
        );
        handle(&hub, b, "Leave", json!({})).unwrap();
        assert!(hub.groups().is_empty());
    }

    #[test]
    fn late_joiner_receives_queue_and_current_state() {
        let hub = SyncPlayHub::default();
        let (a, b) = (session(), session());
        let (tb, mut rb) = tokio::sync::mpsc::unbounded_channel();
        hub.register_socket(b, tb);
        let info = handle(&hub, a, "New", json!({})).unwrap().unwrap();
        handle(&hub, a, "SetNewQueue", json!({"PlayingQueue": ["x"]})).unwrap();
        handle(&hub, a, "Ready", json!({})).unwrap();
        handle(&hub, b, "Join", json!({"GroupId": info["GroupId"]})).unwrap();
        let got = messages(&mut rb);
        assert!(got.iter().any(|m| m["Data"]["Type"] == "PlayQueue"));
        // The group holds for the newcomer, then everyone plays on together.
        assert!(got.iter().any(|m| m["Data"]["Command"] == "Pause"));
        assert!(!got.iter().any(|m| m["Data"]["Command"] == "Unpause"));
        handle(&hub, b, "Ready", json!({})).unwrap();
        assert!(
            messages(&mut rb)
                .iter()
                .any(|m| m["Data"]["Command"] == "Unpause")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_member_whose_app_closed_neither_blocks_nor_stays() {
        let hub = SyncPlayHub::new();
        let (a, b) = (session(), session());
        let (ta, mut ra) = tokio::sync::mpsc::unbounded_channel();
        let (tb, rb) = tokio::sync::mpsc::unbounded_channel();
        hub.register_socket(a, ta);
        hub.register_socket(b, tb);
        let info = handle(&hub, a, "New", json!({})).unwrap().unwrap();
        handle(&hub, b, "Join", json!({"GroupId": info["GroupId"]})).unwrap();
        handle(&hub, a, "SetNewQueue", json!({"PlayingQueue": ["x"]})).unwrap();
        handle(&hub, a, "Ready", json!({})).unwrap();
        messages(&mut ra);

        drop(rb);
        hub.socket_closed(b);
        assert!(
            messages(&mut ra)
                .iter()
                .any(|m| m["Data"]["Command"] == "Unpause")
        );
        // Back in time: still a member.
        let (tb, mut rb) = tokio::sync::mpsc::unbounded_channel();
        hub.register_socket(b, tb);
        hub.rejoin(b, &|id: &str| Some(id.to_string()));
        assert!(
            messages(&mut rb)
                .iter()
                .any(|m| m["Data"]["Type"] == "PlayQueue")
        );
        tokio::time::sleep(ABSENCE_LIMIT * 2).await;
        assert_eq!(
            hub.groups()[0].0["Participants"].as_array().unwrap().len(),
            2
        );

        drop(rb);
        hub.socket_closed(b);
        tokio::time::sleep(ABSENCE_LIMIT * 2).await;
        assert!(
            messages(&mut ra)
                .iter()
                .any(|m| m["Data"]["Type"] == "UserLeft")
        );
        drop(ra);
        hub.socket_closed(a);
        tokio::time::sleep(ABSENCE_LIMIT * 2).await;
        assert!(hub.groups().is_empty());
    }

    #[test]
    fn commands_outside_a_group_say_not_in_group() {
        let hub = SyncPlayHub::default();
        let a = session();
        let (ta, mut ra) = tokio::sync::mpsc::unbounded_channel();
        hub.register_socket(a, ta);
        assert_eq!(handle(&hub, a, "Pause", json!({})).unwrap(), None);
        assert_eq!(messages(&mut ra)[0]["Data"]["Type"], "NotInGroup");
        assert_eq!(
            handle(
                &hub,
                a,
                "Join",
                json!({"GroupId": "00000000-0000-0000-0000-000000000000"})
            ),
            Err(StatusCode::NOT_FOUND)
        );
    }
}
