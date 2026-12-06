use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AuthenticationMethodSnapshot {
    LocalPassword,
    RefreshToken,
    SessionToken,
    System,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionEventKindSnapshot {
    Started,
    Refreshed,
    Revoked,
    UserSessionsRevoked,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoleSnapshot {
    Anonymous,
    User,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GlobalEntitlementSnapshot {
    UsersRead,
    UsersManage,
    ApiKeysManage,
    LibraryAdmin,
    CollectionsManageAny,
    SessionsViewAny,
    SessionsControlAny,
    PlaybackControlAny,
    DevicesViewAny,
    DevicesManageAny,
    NotificationsManageAny,
    MetadataManageAny,
    ArtworkManageAny,
    SubtitlesManageAny,
    LyricsManageAny,
    TrickplayManageAny,
    PluginsManage,
    OperationsRead,
    OperationsManage,
    BackupsManage,
    ServerLifecycleManage,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibraryActionSnapshot {
    Browse,
    Play,
    Download,
    MetadataManage,
    DeleteContent,
    Manage,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeviceActionSnapshot {
    Use,
    Manage,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionActionSnapshot {
    View,
    Control,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionDeviceSnapshot {
    pub id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub id: String,
    pub user_id: String,
    pub device_id: String,
    pub authentication: AuthenticationMethodSnapshot,
    pub last_seen_at_ms: String,
    pub revoked: bool,
    pub device: Option<SessionDeviceSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserPolicySnapshot {
    pub remote_access_allowed: bool,
    pub playback_allowed: bool,
    pub download_allowed: bool,
    pub transcoding_allowed: bool,
    pub max_active_sessions: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryAccessSnapshot {
    pub library_id: String,
    pub actions: Vec<LibraryActionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceAccessSnapshot {
    pub device_id: String,
    pub actions: Vec<DeviceActionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionAccessSnapshot {
    pub session_id: String,
    pub actions: Vec<SessionActionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ViewerAccessSnapshot {
    pub global: Vec<GlobalEntitlementSnapshot>,
    pub libraries: Vec<LibraryAccessSnapshot>,
    pub devices: Vec<DeviceAccessSnapshot>,
    pub sessions: Vec<SessionAccessSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ViewerSnapshot {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub disabled: bool,
    pub role: RoleSnapshot,
    pub policy: UserPolicySnapshot,
    pub access: ViewerAccessSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewerQuerySnapshot {
    pub viewer: Option<ViewerSnapshot>,
    pub session: Option<SessionSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurrentSessionSnapshot {
    pub session: Option<SessionSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionListSnapshot {
    pub sessions: Vec<SessionSnapshot>,
}

#[derive(Debug, thiserror::Error)]
pub enum IdentityDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl ViewerQuerySnapshot {
    pub fn viewer_graphql_value(data: &Value) -> Result<&Value, IdentityDecodeError> {
        decode_identity_graphql_field_value(data, "viewer")
    }

    pub fn session_graphql_value(data: &Value) -> Result<&Value, IdentityDecodeError> {
        decode_identity_graphql_field_value(data, "session")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, IdentityDecodeError> {
        Ok(Self {
            viewer: decode_optional_identity_graphql_field(data, "viewer")?,
            session: decode_optional_identity_graphql_field(data, "session")?,
        })
    }
}

impl CurrentSessionSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, IdentityDecodeError> {
        decode_identity_graphql_field_value(data, "session")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, IdentityDecodeError> {
        Ok(Self {
            session: decode_optional_identity_graphql_field(data, "session")?,
        })
    }
}

impl SessionListSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, IdentityDecodeError> {
        decode_identity_graphql_field_value(data, "sessions")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, IdentityDecodeError> {
        Ok(Self {
            sessions: decode_identity_graphql_field(data, "sessions")?,
        })
    }
}

fn decode_identity_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, IdentityDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_identity_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| IdentityDecodeError::InvalidPayload { field, source })
}

fn decode_optional_identity_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<Option<T>, IdentityDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_identity_graphql_field_value(data, field)?;

    if payload.is_null() {
        return Ok(None);
    }

    serde_json::from_value(payload.clone())
        .map(Some)
        .map_err(|source| IdentityDecodeError::InvalidPayload { field, source })
}

fn decode_identity_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, IdentityDecodeError> {
    data.get(field)
        .ok_or(IdentityDecodeError::MissingField { field })
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: SessionEventKindSnapshot,
    pub user_id: String,
    pub session_id: Option<String>,
    pub session: Option<SessionSnapshot>,
    pub revoked_session_count: Option<i32>,
    pub except_session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSession {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub session: SessionSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionEventHistoryBatchError {
    #[error("GraphQL sessionEventHistory response did not include sessionEventHistory")]
    MissingSessionEventHistory,
    #[error("invalid session event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct SessionEventHistoryBatch {
    session_event_history: Value,
    events: Vec<SessionEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct SessionProjectionState {
    sessions: BTreeMap<String, ProjectedSession>,
    latest_sequence: Option<u64>,
}

impl SessionEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, SessionEventHistoryBatchError> {
        let session_event_history = data
            .get("sessionEventHistory")
            .cloned()
            .ok_or(SessionEventHistoryBatchError::MissingSessionEventHistory)?;
        let events =
            serde_json::from_value::<Vec<SessionEventSnapshot>>(session_event_history.clone())
                .map_err(SessionEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            session_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<SessionEventSnapshot>) {
        (self.session_event_history, self.events)
    }
}

impl SessionProjectionState {
    pub fn replace_sessions<I>(&mut self, sessions: I)
    where
        I: IntoIterator<Item = SessionSnapshot>,
    {
        self.sessions = sessions
            .into_iter()
            .map(|session| {
                (
                    session.id.clone(),
                    ProjectedSession {
                        sequence: 0,
                        occurred_at_ms: session_last_seen_ms(&session),
                        session,
                    },
                )
            })
            .collect();
    }

    pub fn replace_session(&mut self, session: SessionSnapshot) {
        self.sessions.insert(
            session.id.clone(),
            ProjectedSession {
                sequence: 0,
                occurred_at_ms: session_last_seen_ms(&session),
                session,
            },
        );
    }

    pub fn apply_event(&mut self, event: SessionEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        match event.event_kind {
            SessionEventKindSnapshot::Started | SessionEventKindSnapshot::Refreshed => {
                self.apply_session_event(event.sequence, event.occurred_at_ms, event.session)
            }
            SessionEventKindSnapshot::Revoked => self.apply_revoked_event(event),
            SessionEventKindSnapshot::UserSessionsRevoked => {
                self.apply_user_sessions_revoked(event)
            }
        }
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = SessionEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, session_id: &str) -> Option<&ProjectedSession> {
        self.sessions.get(session_id)
    }

    pub fn sessions(&self) -> impl Iterator<Item = &ProjectedSession> {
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

    fn apply_session_event(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        session: Option<SessionSnapshot>,
    ) -> bool {
        let Some(session) = session else {
            return false;
        };
        if self
            .sessions
            .get(&session.id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.sessions.insert(
            session.id.clone(),
            ProjectedSession {
                sequence,
                occurred_at_ms,
                session,
            },
        );
        true
    }

    fn apply_revoked_event(&mut self, event: SessionEventSnapshot) -> bool {
        if event.session.is_some() {
            return self.apply_session_event(event.sequence, event.occurred_at_ms, event.session);
        }

        let Some(session_id) = event.session_id else {
            return false;
        };
        let Some(projected) = self.sessions.get_mut(&session_id) else {
            return false;
        };
        if projected.sequence > event.sequence {
            return false;
        }
        projected.sequence = event.sequence;
        projected.occurred_at_ms = event.occurred_at_ms;
        projected.session.revoked = true;
        true
    }

    fn apply_user_sessions_revoked(&mut self, event: SessionEventSnapshot) -> bool {
        let mut applied = false;
        for projected in self.sessions.values_mut() {
            if projected.session.user_id != event.user_id {
                continue;
            }
            if event
                .except_session_id
                .as_ref()
                .is_some_and(|except| projected.session.id == *except)
            {
                continue;
            }
            if projected.sequence > event.sequence {
                continue;
            }
            projected.sequence = event.sequence;
            projected.occurred_at_ms = event.occurred_at_ms;
            projected.session.revoked = true;
            applied = true;
        }
        applied
    }
}

fn session_last_seen_ms(session: &SessionSnapshot) -> u64 {
    session.last_seen_at_ms.parse::<u64>().unwrap_or_default()
}
