use std::str::FromStr;

use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::events::{
    SESSION_REFRESHED_TOPIC, SESSION_REVOKED_TOPIC, SESSION_STARTED_TOPIC, SessionRefreshed,
    SessionRevoked, SessionStarted, USER_SESSIONS_REVOKED_TOPIC, UserSessionsRevoked,
};
use volt_model::identity::ids::{SessionId, UserId};
use volt_model::identity::session::SessionSummary;
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::event_bus::EventBus;

use crate::context::{app_context, request_actor};
use crate::identity::types::{SessionEventFilterInput, SessionEventKindType, SessionEventType};
use crate::long::Long;

#[derive(Default)]
pub struct IdentitySubscription;

#[Subscription]
impl IdentitySubscription {
    async fn session_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<SessionEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = SessionEventType>> {
        let filter = SessionEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        validate_session_event_filter(&api.app, actor, &filter)?;
        Ok(session_event_stream(
            api.app.event_bus(),
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SessionEventFilter {
    user_id: Option<UserId>,
    session_id: Option<SessionId>,
    current_session_only: bool,
}

impl SessionEventFilter {
    pub(super) fn from_input(
        input: Option<SessionEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            user_id: input.user_id.as_deref().map(parse_user_id).transpose()?,
            session_id: input
                .session_id
                .as_deref()
                .map(parse_session_id)
                .transpose()?,
            current_session_only: input.current_session_only.unwrap_or(false),
        })
    }
}

pub(super) fn validate_session_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &SessionEventFilter,
) -> async_graphql::Result<()> {
    let visible_sessions = visible_sessions(app, actor)?;
    if filter.current_session_only && actor.session_id().is_none() {
        return Err(async_graphql::Error::new(
            "current session filter requires an authenticated session",
        ));
    }
    if let Some(session_id) = filter.session_id
        && !visible_sessions
            .iter()
            .any(|session| session.id == session_id)
    {
        return Err(async_graphql::Error::new("session not found"));
    }
    Ok(())
}

fn session_event_stream(
    event_bus: std::sync::Arc<EventBus>,
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: SessionEventFilter,
) -> impl tokio_stream::Stream<Item = SessionEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "session subscription lagged and dropped events"
                );
                return None;
            }
        };
        session_event_from_envelope(&app, &actor, filter, event)
    })
}

pub(super) fn session_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: SessionEventFilter,
    event: EventEnvelope,
) -> Option<SessionEventType> {
    let parsed = parse_session_event(event)?;
    if filter
        .user_id
        .is_some_and(|user_id| user_id != parsed.user_id)
    {
        return None;
    }

    let visible_sessions = app.sessions(actor).ok()?;
    let current_session_id = filter
        .current_session_only
        .then(|| actor.session_id())
        .flatten();
    // The stored payload stands in for sessions that have since ended, but only for
    // the account's own events or an administrator; never for another user's.
    let may_see_payload_session =
        actor.is_system || actor.is_admin() || actor.user_id() == Some(parsed.user_id);
    let projected_session = parsed
        .session_id
        .and_then(|session_id| visible_session(&visible_sessions, session_id))
        .or_else(|| parsed.session.clone().filter(|_| may_see_payload_session));

    if let Some(current_session_id) = current_session_id
        && !session_event_applies_to_session(&parsed, &visible_sessions, current_session_id)
    {
        return None;
    }

    if let Some(filter_session_id) = filter.session_id
        && !session_event_applies_to_session(&parsed, &visible_sessions, filter_session_id)
    {
        return None;
    }

    if !session_event_is_visible(
        actor,
        &visible_sessions,
        &parsed,
        projected_session.as_ref(),
    ) {
        return None;
    }

    Some(SessionEventType {
        sequence: Long(parsed.sequence),
        occurred_at_ms: Long(parsed.occurred_at_ms),
        event_kind: parsed.event_kind,
        user_id: parsed.user_id.to_string(),
        session_id: parsed.session_id.map(|session_id| session_id.to_string()),
        session: projected_session.map(Into::into),
        revoked_session_count: parsed
            .revoked_session_count
            .and_then(|count| i32::try_from(count).ok()),
        except_session_id: parsed
            .except_session_id
            .map(|session_id| session_id.to_string()),
    })
}

#[derive(Debug)]
struct ParsedSessionEvent {
    sequence: u64,
    occurred_at_ms: u64,
    event_kind: SessionEventKindType,
    user_id: UserId,
    session_id: Option<SessionId>,
    session: Option<SessionSummary>,
    revoked_session_count: Option<u32>,
    except_session_id: Option<SessionId>,
}

fn parse_session_event(event: EventEnvelope) -> Option<ParsedSessionEvent> {
    let sequence = event.sequence;
    let occurred_at_ms = event.occurred_at.0;
    match event.topic.0.as_str() {
        SESSION_STARTED_TOPIC => {
            let payload = serde_json::from_value::<SessionStarted>(event.payload).ok()?;
            Some(ParsedSessionEvent {
                sequence,
                occurred_at_ms,
                event_kind: SessionEventKindType::Started,
                user_id: payload.viewer.id,
                session_id: Some(payload.session.id),
                session: Some(payload.session),
                revoked_session_count: None,
                except_session_id: None,
            })
        }
        SESSION_REFRESHED_TOPIC => {
            let payload = serde_json::from_value::<SessionRefreshed>(event.payload).ok()?;
            Some(ParsedSessionEvent {
                sequence,
                occurred_at_ms,
                event_kind: SessionEventKindType::Refreshed,
                user_id: payload.user_id,
                session_id: Some(payload.session.id),
                session: Some(payload.session),
                revoked_session_count: None,
                except_session_id: None,
            })
        }
        SESSION_REVOKED_TOPIC => {
            let payload = serde_json::from_value::<SessionRevoked>(event.payload).ok()?;
            Some(ParsedSessionEvent {
                sequence,
                occurred_at_ms,
                event_kind: SessionEventKindType::Revoked,
                user_id: payload.user_id,
                session_id: Some(payload.session_id),
                session: None,
                revoked_session_count: None,
                except_session_id: None,
            })
        }
        USER_SESSIONS_REVOKED_TOPIC => {
            let payload = serde_json::from_value::<UserSessionsRevoked>(event.payload).ok()?;
            Some(ParsedSessionEvent {
                sequence,
                occurred_at_ms,
                event_kind: SessionEventKindType::UserSessionsRevoked,
                user_id: payload.user_id,
                session_id: None,
                session: None,
                revoked_session_count: Some(payload.revoked_session_count),
                except_session_id: payload.except_session_id,
            })
        }
        _ => None,
    }
}

fn session_event_applies_to_session(
    event: &ParsedSessionEvent,
    visible_sessions: &[SessionSummary],
    session_id: SessionId,
) -> bool {
    if event
        .session_id
        .is_some_and(|event_session_id| event_session_id == session_id)
    {
        return true;
    }
    event.event_kind == SessionEventKindType::UserSessionsRevoked
        && event.except_session_id != Some(session_id)
        && visible_sessions
            .iter()
            .any(|session| session.id == session_id && session.user_id == event.user_id)
}

fn session_event_is_visible(
    actor: &ActorContext,
    visible_sessions: &[SessionSummary],
    event: &ParsedSessionEvent,
    projected_session: Option<&SessionSummary>,
) -> bool {
    if projected_session.is_some() {
        return true;
    }
    event.event_kind == SessionEventKindType::UserSessionsRevoked
        && (actor.user_id() == Some(event.user_id)
            || visible_sessions
                .iter()
                .any(|session| session.user_id == event.user_id))
}

fn visible_sessions(app: &App, actor: &ActorContext) -> async_graphql::Result<Vec<SessionSummary>> {
    app.sessions(actor)
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn visible_session(sessions: &[SessionSummary], session_id: SessionId) -> Option<SessionSummary> {
    sessions
        .iter()
        .find(|session| session.id == session_id)
        .cloned()
}

fn parse_user_id(value: &str) -> async_graphql::Result<UserId> {
    UserId::from_str(value.trim()).map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_session_id(value: &str) -> async_graphql::Result<SessionId> {
    SessionId::from_str(value.trim()).map_err(|error| async_graphql::Error::new(error.to_string()))
}
