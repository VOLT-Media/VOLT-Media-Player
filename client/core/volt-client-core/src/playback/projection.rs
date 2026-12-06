use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use crate::artwork::projection::{
    PrimaryArtworkSnapshot, PrimaryArtworkSourceSnapshot, PrimaryArtworkStatusSnapshot,
};

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackItemKindSnapshot {
    Movie,
    Episode,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackMethodSnapshot {
    DirectFile,
    HlsRemux,
    HlsTranscode,
    Unsupported,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackStateSnapshot {
    Created,
    Starting,
    Ready,
    Active,
    Seeking,
    Idle,
    Ended,
    Failed,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackSessionEventKindSnapshot {
    Started,
    ProgressReported,
    Seeked,
    Ended,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackBookmarkEventKindSnapshot {
    Updated,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationExecutionModeSnapshot {
    FullHardware,
    EncodeOnlyHybrid,
    SoftwareOnly,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationStackKindSnapshot {
    Qsv,
    Vaapi,
    Nvenc,
    Amf,
    V4l2m2m,
    Videotoolbox,
    Rkmpp,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscodeExecutionPathSnapshot {
    pub mode: HardwareAccelerationExecutionModeSnapshot,
    pub stack_kind: Option<HardwareAccelerationStackKindSnapshot>,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackAuthSessionSnapshot {
    pub id: String,
    pub revoked: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackDeviceSnapshot {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSessionSnapshot {
    pub id: String,
    pub auth_session_id: String,
    pub user_id: String,
    pub device_id: String,
    pub auth_session: Option<PlaybackAuthSessionSnapshot>,
    pub device: Option<PlaybackDeviceSnapshot>,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub playable_ref: String,
    pub media_source_id: String,
    pub selected_method: PlaybackMethodSnapshot,
    pub state: PlaybackStateSnapshot,
    pub position_ms: u64,
    pub is_paused: bool,
    pub is_muted: bool,
    pub volume_level: Option<u32>,
    pub runtime_ms: Option<u64>,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub last_activity_at_ms: u64,
    pub stopped_at_ms: Option<u64>,
    pub worker_attached: bool,
    pub transcode_execution_path: Option<TranscodeExecutionPathSnapshot>,
    pub terminal_failure_summary: Option<String>,
    pub active_lease_id: Option<String>,
    pub active_lease_expires_at_ms: Option<u64>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackBookmarkSnapshot {
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub playable_ref: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: u64,
    pub resumable: bool,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSessionEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: PlaybackSessionEventKindSnapshot,
    pub playback_session_id: String,
    pub item_kind: Option<PlaybackItemKindSnapshot>,
    pub item_id: Option<String>,
    pub playable_ref: Option<String>,
    pub media_source_id: Option<String>,
    pub method: Option<PlaybackMethodSnapshot>,
    pub position_ms: Option<u64>,
    pub state: Option<PlaybackStateSnapshot>,
    pub is_paused: Option<bool>,
    pub is_muted: Option<bool>,
    pub volume_level: Option<u32>,
    pub session: Option<PlaybackSessionSnapshot>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackBookmarkEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: PlaybackBookmarkEventKindSnapshot,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub playable_ref: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub resumable: bool,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedPlaybackSession {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub session: PlaybackSessionSnapshot,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedPlaybackBookmark {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub bookmark: PlaybackBookmarkSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackSessionDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackBookmarkDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackEventHistoryBatchError {
    #[error("GraphQL playbackEventHistory response did not include playbackEventHistory")]
    MissingPlaybackEventHistory,
    #[error("invalid playback event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackBookmarkEventHistoryBatchError {
    #[error(
        "GraphQL playbackBookmarkEventHistory response did not include playbackBookmarkEventHistory"
    )]
    MissingPlaybackBookmarkEventHistory,
    #[error("invalid playback bookmark event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct PlaybackEventHistoryBatch {
    playback_event_history: Value,
    events: Vec<PlaybackSessionEventSnapshot>,
}

#[derive(Debug, Clone)]
pub struct PlaybackBookmarkEventHistoryBatch {
    playback_bookmark_event_history: Value,
    events: Vec<PlaybackBookmarkEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct PlaybackSessionProjectionState {
    sessions: BTreeMap<String, ProjectedPlaybackSession>,
    latest_sequence: Option<u64>,
}

#[derive(Debug, Default)]
pub struct PlaybackBookmarkProjectionState {
    bookmarks: BTreeMap<String, ProjectedPlaybackBookmark>,
    latest_sequence: Option<u64>,
}

impl PlaybackSessionSnapshot {
    pub fn playback_session_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field_value(data, "playbackSession")
    }

    pub fn report_progress_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field_value(data, "reportPlaybackProgress")
    }

    pub fn ping_graphql_value(data: &Value) -> Result<&Value, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field_value(data, "pingPlaybackSession")
    }

    pub fn end_graphql_value(data: &Value) -> Result<&Value, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field_value(data, "endPlaybackSession")
    }

    pub fn from_report_progress_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field(data, "reportPlaybackProgress")
    }

    pub fn from_playback_session_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field(data, "playbackSession")
    }

    pub fn from_ping_graphql_data(data: &Value) -> Result<Self, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field(data, "pingPlaybackSession")
    }

    pub fn from_end_graphql_data(data: &Value) -> Result<Self, PlaybackSessionDecodeError> {
        decode_playback_session_graphql_field(data, "endPlaybackSession")
    }
}

impl PlaybackBookmarkSnapshot {
    pub fn playback_bookmark_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field_value(data, "playbackBookmark")
    }

    pub fn playback_bookmark_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field_value(data, "playbackBookmarkForPlayable")
    }

    pub fn set_position_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field_value(data, "setPlaybackBookmarkPositionForPlayable")
    }

    pub fn from_playback_bookmark_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field(data, "playbackBookmark")
    }

    pub fn from_playback_bookmark_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field(data, "playbackBookmarkForPlayable")
    }

    pub fn from_set_position_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, PlaybackBookmarkDecodeError> {
        decode_playback_bookmark_graphql_field(data, "setPlaybackBookmarkPositionForPlayable")
    }
}

impl PlaybackEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaybackEventHistoryBatchError> {
        let playback_event_history = data
            .get("playbackEventHistory")
            .cloned()
            .ok_or(PlaybackEventHistoryBatchError::MissingPlaybackEventHistory)?;
        let events = serde_json::from_value::<Vec<PlaybackSessionEventSnapshot>>(
            playback_event_history.clone(),
        )
        .map_err(PlaybackEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            playback_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<PlaybackSessionEventSnapshot>) {
        (self.playback_event_history, self.events)
    }
}

impl PlaybackBookmarkEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaybackBookmarkEventHistoryBatchError> {
        let playback_bookmark_event_history = data
            .get("playbackBookmarkEventHistory")
            .cloned()
            .ok_or(PlaybackBookmarkEventHistoryBatchError::MissingPlaybackBookmarkEventHistory)?;
        let events = serde_json::from_value::<Vec<PlaybackBookmarkEventSnapshot>>(
            playback_bookmark_event_history.clone(),
        )
        .map_err(PlaybackBookmarkEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            playback_bookmark_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<PlaybackBookmarkEventSnapshot>) {
        (self.playback_bookmark_event_history, self.events)
    }
}

fn decode_playback_session_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, PlaybackSessionDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_playback_session_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| PlaybackSessionDecodeError::InvalidPayload { field, source })
}

fn decode_playback_session_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, PlaybackSessionDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(PlaybackSessionDecodeError::MissingField { field })
}

fn decode_playback_bookmark_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, PlaybackBookmarkDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_playback_bookmark_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| PlaybackBookmarkDecodeError::InvalidPayload { field, source })
}

fn decode_playback_bookmark_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, PlaybackBookmarkDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(PlaybackBookmarkDecodeError::MissingField { field })
}

impl PlaybackSessionProjectionState {
    pub fn replace_sessions<I>(&mut self, sessions: I)
    where
        I: IntoIterator<Item = PlaybackSessionSnapshot>,
    {
        self.sessions = sessions
            .into_iter()
            .map(|session| {
                (
                    session.id.clone(),
                    ProjectedPlaybackSession {
                        sequence: 0,
                        occurred_at_ms: session.updated_at_ms,
                        session,
                        primary_artwork: None,
                    },
                )
            })
            .collect();
    }

    pub fn replace_session(&mut self, session: PlaybackSessionSnapshot) {
        self.sessions.insert(
            session.id.clone(),
            ProjectedPlaybackSession {
                sequence: 0,
                occurred_at_ms: session.updated_at_ms,
                session,
                primary_artwork: None,
            },
        );
    }

    pub fn apply_event(&mut self, event: PlaybackSessionEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if let Some(session) = event.session {
            return self.upsert_session(
                event.sequence,
                event.occurred_at_ms,
                session,
                event.primary_artwork,
            );
        }

        self.apply_partial_event(event)
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = PlaybackSessionEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, playback_session_id: &str) -> Option<&ProjectedPlaybackSession> {
        self.sessions.get(playback_session_id)
    }

    pub fn sessions(&self) -> impl Iterator<Item = &ProjectedPlaybackSession> {
        self.sessions.values()
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }

    fn upsert_session(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        session: PlaybackSessionSnapshot,
        primary_artwork: Option<PrimaryArtworkSnapshot>,
    ) -> bool {
        if self
            .sessions
            .get(&session.id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }

        self.sessions.insert(
            session.id.clone(),
            ProjectedPlaybackSession {
                sequence,
                occurred_at_ms,
                session,
                primary_artwork,
            },
        );
        true
    }

    fn apply_partial_event(&mut self, event: PlaybackSessionEventSnapshot) -> bool {
        let Some(projected) = self.sessions.get_mut(&event.playback_session_id) else {
            return false;
        };
        if projected.sequence > event.sequence {
            return false;
        }

        projected.sequence = event.sequence;
        projected.occurred_at_ms = event.occurred_at_ms;
        if let Some(position_ms) = event.position_ms {
            projected.session.position_ms = position_ms;
        }
        if let Some(state) = event.state {
            projected.session.state = state;
        } else if event.event_kind == PlaybackSessionEventKindSnapshot::Ended {
            projected.session.state = PlaybackStateSnapshot::Ended;
        }
        if let Some(is_paused) = event.is_paused {
            projected.session.is_paused = is_paused;
        }
        if let Some(is_muted) = event.is_muted {
            projected.session.is_muted = is_muted;
        }
        if let Some(volume_level) = event.volume_level {
            projected.session.volume_level = Some(volume_level);
        }
        if let Some(primary_artwork) = event.primary_artwork {
            projected.primary_artwork = Some(primary_artwork);
        }
        true
    }
}

impl PlaybackBookmarkProjectionState {
    pub fn replace_bookmarks<I>(&mut self, bookmarks: I)
    where
        I: IntoIterator<Item = PlaybackBookmarkSnapshot>,
    {
        self.bookmarks = bookmarks
            .into_iter()
            .map(|bookmark| {
                (
                    bookmark.playable_ref.clone(),
                    ProjectedPlaybackBookmark {
                        sequence: 0,
                        occurred_at_ms: bookmark.updated_at_ms,
                        bookmark,
                    },
                )
            })
            .collect();
    }

    pub fn replace_bookmark(&mut self, bookmark: PlaybackBookmarkSnapshot) {
        self.bookmarks.insert(
            bookmark.playable_ref.clone(),
            ProjectedPlaybackBookmark {
                sequence: 0,
                occurred_at_ms: bookmark.updated_at_ms,
                bookmark,
            },
        );
    }

    pub fn apply_event(&mut self, event: PlaybackBookmarkEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .bookmarks
            .get(&event.playable_ref)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        self.bookmarks.insert(
            event.playable_ref.clone(),
            ProjectedPlaybackBookmark {
                sequence: event.sequence,
                occurred_at_ms: event.occurred_at_ms,
                bookmark: PlaybackBookmarkSnapshot {
                    item_kind: event.item_kind,
                    item_id: event.item_id,
                    playable_ref: event.playable_ref,
                    position_ms: event.position_ms,
                    runtime_ms: event.runtime_ms,
                    updated_at_ms: event.occurred_at_ms,
                    resumable: event.resumable,
                    primary_artwork: event.primary_artwork,
                },
            },
        );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = PlaybackBookmarkEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, playable_ref: &str) -> Option<&ProjectedPlaybackBookmark> {
        self.bookmarks.get(playable_ref)
    }

    pub fn bookmarks(&self) -> impl Iterator<Item = &ProjectedPlaybackBookmark> {
        self.bookmarks.values()
    }

    pub fn len(&self) -> usize {
        self.bookmarks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bookmarks.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}
