use async_graphql::{Context, Object};
use std::str::FromStr;
use volt_model::identity::ids::UserId;
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_action, request_actor};
use crate::devices::types::DeviceType;
use crate::identity::subscription::{
    SessionEventFilter, session_event_from_envelope, validate_session_event_filter,
};
use crate::identity::types::{
    AuthProviderType, OwnerBootstrapStatusType, SessionEventHistoryInputType, SessionEventType,
    SessionType, UserType, ViewerType,
};
use crate::long::Long;

#[derive(Default)]
pub struct IdentityQuery;

#[Object]
impl IdentityQuery {
    async fn authenticator_enabled(&self,ctx:&Context<'_>)->async_graphql::Result<bool>{
        app_context(ctx).app.authenticator_enabled(request_actor(ctx)).map_err(to_graphql_error)
    }
    async fn viewer(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<ViewerType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(viewer) = api.app.viewer(actor) else {
            return Ok(None);
        };
        let session = api.app.session(actor).map(SessionType::from);
        let device = api
            .app
            .current_device(actor)
            .map_err(to_graphql_error)?
            .map(DeviceType::from);
        Ok(Some(
            ViewerType::new(viewer, actor.viewer_access())
                .with_session(session)
                .with_device(device),
        ))
    }

    async fn session(&self, ctx: &Context<'_>) -> Option<SessionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app.session(actor).map(SessionType::from)
    }

    async fn server_signing_key_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<SigningKeyStatus>> {
        Ok(app_context(ctx)
            .app
            .signing_key_status(request_actor(ctx))
            .map_err(to_graphql_error)?
            .map(|(fingerprint, updated_at_ms)| SigningKeyStatus {
                fingerprint,
                updated_at_ms: Long(updated_at_ms),
            }))
    }

    async fn sessions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<SessionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let sessions = api.app.sessions(actor).map_err(to_graphql_error)?;
        Ok(sessions.into_iter().map(SessionType::from).collect())
    }

    async fn session_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<SessionEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<SessionEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = session_history_parts(input)?;
        validate_session_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .session_event_history(actor, after_sequence, limit)
            .map_err(to_graphql_error)?;
        Ok(events
            .into_iter()
            .filter_map(|event| session_event_from_envelope(&api.app, actor, filter, event))
            .collect())
    }

    async fn users(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<UserType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let users = api.app.users(actor).map_err(to_graphql_error)?;
        Ok(users.into_iter().map(UserType::from).collect())
    }

    async fn user(&self, ctx: &Context<'_>, id: String) -> async_graphql::Result<Option<UserType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let user_id = UserId::from_str(&id).map_err(to_graphql_error)?;
        api.app
            .user(actor, user_id)
            .map(|user| user.map(UserType::from))
            .map_err(to_graphql_error)
    }

    async fn auth_providers(&self, ctx: &Context<'_>) -> Vec<AuthProviderType> {
        let api = app_context(ctx);
        api.app
            .auth_providers()
            .into_iter()
            .map(AuthProviderType::from)
            .collect()
    }

    async fn owner_bootstrap_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<OwnerBootstrapStatusType> {
        let api = app_context(ctx);
        // Only the server computer may create the owner, so other devices are told
        // before they fill in a form that would be refused.
        let allowed = !request_action(ctx).request_is_remote
            && api
                .app
                .owner_bootstrap_allowed()
                .map_err(to_graphql_error)?;
        Ok(OwnerBootstrapStatusType { allowed })
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}

fn session_history_parts(
    input: Option<SessionEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, SessionEventFilter)> {
    let input = input.unwrap_or_default();
    let limit = input.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
    if limit <= 0 {
        return Err(async_graphql::Error::new(
            "event history limit must be positive",
        ));
    }
    let limit = u32::try_from(limit)
        .map_err(|_| async_graphql::Error::new("event history limit is too large"))?;
    if limit > MAX_EVENT_HISTORY_LIMIT {
        return Err(async_graphql::Error::new(format!(
            "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
        )));
    }
    let filter = SessionEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}


#[derive(async_graphql::SimpleObject)]
struct SigningKeyStatus {
    fingerprint: String,
    updated_at_ms: Long<i64>,
}
