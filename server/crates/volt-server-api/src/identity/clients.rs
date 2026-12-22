use std::str::FromStr;

use async_graphql::{
    ComplexObject, Context, Enum, InputObject, InputValueError, InputValueResult, Object, Scalar,
    ScalarType, SimpleObject, Value,
};
use chrono::{DateTime, SecondsFormat, Utc};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_server_core::clients::model::{
    AuthorizedClient, ClientAuthorizationError, ClientAuthorizationOutcome,
    ClientAuthorizationRequestCommand, ClientAuthorizationState, ClientSelector,
    ServerAccessPolicy, ServerAccessPolicyUpdate, ServerIdentity,
};

use crate::context::{
    app_context, request_action, request_actor, request_client, request_metadata,
    response_cookies,
};
use crate::identity::mutation::to_graphql_error;
use crate::identity::types::UserType;

/// Cookie that carries the client token for same-origin browser clients.
pub const CLIENT_TOKEN_COOKIE_NAME: &str = "volt_client";
/// Header that carries the client token for every other client.
pub const CLIENT_TOKEN_HEADER_NAME: &str = "x-volt-client";
/// Client tokens do not expire on their own; they are revoked explicitly.
const CLIENT_TOKEN_COOKIE_MAX_AGE_SECS: u64 = 10 * 365 * 24 * 60 * 60;

/// RFC 3339 timestamp (UTC, millisecond precision).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimeScalar(pub TimestampMs);

#[Scalar(name = "DateTime")]
impl ScalarType for DateTimeScalar {
    fn parse(value: Value) -> InputValueResult<Self> {
        let Value::String(text) = &value else {
            return Err(InputValueError::expected_type(value));
        };
        let parsed = DateTime::parse_from_rfc3339(text).map_err(InputValueError::custom)?;
        let millis = u64::try_from(parsed.timestamp_millis()).map_err(InputValueError::custom)?;
        Ok(Self(TimestampMs(millis)))
    }

    fn to_value(&self) -> Value {
        let formatted = i64::try_from(self.0.0)
            .ok()
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .map(|value| value.to_rfc3339_opts(SecondsFormat::Millis, true))
            .unwrap_or_default();
        Value::String(formatted)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(name = "ClientAuthorizationState")]
pub enum ClientAuthorizationStateType {
    Pending,
    Approved,
    Denied,
    Revoked,
}

impl From<ClientAuthorizationState> for ClientAuthorizationStateType {
    fn from(value: ClientAuthorizationState) -> Self {
        match value {
            ClientAuthorizationState::Pending => Self::Pending,
            ClientAuthorizationState::Approved => Self::Approved,
            ClientAuthorizationState::Denied => Self::Denied,
            ClientAuthorizationState::Revoked => Self::Revoked,
        }
    }
}

impl From<ClientAuthorizationStateType> for ClientAuthorizationState {
    fn from(value: ClientAuthorizationStateType) -> Self {
        match value {
            ClientAuthorizationStateType::Pending => Self::Pending,
            ClientAuthorizationStateType::Approved => Self::Approved,
            ClientAuthorizationStateType::Denied => Self::Denied,
            ClientAuthorizationStateType::Revoked => Self::Revoked,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ClientAuthorizationRequest")]
pub struct ClientAuthorizationRequestType {
    pub state: ClientAuthorizationStateType,
    /// Only while the request is pending.
    pub pairing_code: Option<String>,
    /// Only once: in the first response after approval.
    pub client_token: Option<String>,
    pub poll_after_seconds: i32,
}

impl From<ClientAuthorizationOutcome> for ClientAuthorizationRequestType {
    fn from(value: ClientAuthorizationOutcome) -> Self {
        let poll_after_seconds = i32::try_from(value.poll_after_seconds()).unwrap_or(i32::MAX);
        let pairing_code = match value.client.state {
            ClientAuthorizationState::Pending => value.client.pairing_code,
            _ => None,
        };
        Self {
            state: value.client.state.into(),
            pairing_code,
            client_token: value.client_token,
            poll_after_seconds,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "AuthorizedClient", complex)]
pub struct AuthorizedClientType {
    pub id: String,
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
    pub state: ClientAuthorizationStateType,
    pub pairing_code: Option<String>,
    pub requested_at: DateTimeScalar,
    pub decided_at: Option<DateTimeScalar>,
    pub last_seen_at: Option<DateTimeScalar>,
    pub remote_address: Option<String>,
    #[graphql(skip)]
    pub decided_by_user_id: Option<volt_model::identity::ids::UserId>,
}

#[ComplexObject]
impl AuthorizedClientType {
    async fn decided_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<UserType>> {
        let Some(user_id) = self.decided_by_user_id else {
            return Ok(None);
        };
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .user(actor, user_id)
            .map(|user| user.map(UserType::from))
            .map_err(to_graphql_error)
    }
}

impl From<AuthorizedClient> for AuthorizedClientType {
    fn from(value: AuthorizedClient) -> Self {
        let pairing_code = match value.state {
            ClientAuthorizationState::Pending => value.pairing_code,
            _ => None,
        };
        Self {
            id: value.id.to_string(),
            client_device_id: value.client_device_id,
            name: value.name,
            platform: value.platform,
            state: value.state.into(),
            pairing_code,
            requested_at: DateTimeScalar(value.requested_at),
            decided_at: value.decided_at.map(DateTimeScalar),
            last_seen_at: value.last_seen_at.map(DateTimeScalar),
            remote_address: value.remote_address,
            decided_by_user_id: value.decided_by,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ServerIdentity")]
pub struct ServerIdentityType {
    pub id: String,
    pub name: String,
    pub version: String,
    pub owner_setup_required: bool,
    pub account_creation_allowed: bool,
}

impl From<ServerIdentity> for ServerIdentityType {
    fn from(value: ServerIdentity) -> Self {
        Self {
            id: value.id,
            name: value.name,
            version: value.version,
            owner_setup_required: value.owner_setup_required,
            account_creation_allowed: value.account_creation_allowed,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ServerAccessPolicy")]
pub struct ServerAccessPolicyType {
    pub account_creation_allowed: bool,
    pub trust_loopback_clients: bool,
}

impl From<ServerAccessPolicy> for ServerAccessPolicyType {
    fn from(value: ServerAccessPolicy) -> Self {
        Self {
            account_creation_allowed: value.account_creation_allowed,
            trust_loopback_clients: value.trust_loopback_clients,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "ClientAuthorizationInput")]
pub struct ClientAuthorizationInput {
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "ServerAccessPolicyInput")]
pub struct ServerAccessPolicyInput {
    pub account_creation_allowed: Option<bool>,
    pub trust_loopback_clients: Option<bool>,
}

#[derive(Default)]
pub struct ClientsQuery;

#[Object]
impl ClientsQuery {
    /// Public status only. The original requester already holds its private
    /// credential; polling by a public device ID must never disclose it.
    async fn client_authorization_status(
        &self,
        ctx: &Context<'_>,
        client_device_id: String,
    ) -> async_graphql::Result<ClientAuthorizationRequestType> {
        let api = app_context(ctx);
        let outcome = api
            .app
            .client_authorization_status(&client_device_id)
            .map_err(to_graphql_error)?;
        set_client_cookie_for(ctx, &outcome);
        Ok(outcome.into())
    }

    /// Requires an approved client (enforced by the HTTP gate).
    async fn server_identity(&self, ctx: &Context<'_>) -> async_graphql::Result<ServerIdentityType> {
        let api = app_context(ctx);
        api.app
            .server_identity()
            .map(ServerIdentityType::from)
            .map_err(to_graphql_error)
    }

    /// Admin: authorised, pending and rejected clients, newest request first.
    async fn clients(
        &self,
        ctx: &Context<'_>,
        state: Option<ClientAuthorizationStateType>,
    ) -> async_graphql::Result<Vec<AuthorizedClientType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let clients = api
            .app
            .authorized_clients(actor, state.map(Into::into))
            .map_err(to_graphql_error)?;
        Ok(clients.into_iter().map(AuthorizedClientType::from).collect())
    }

    /// Admin: the full access policy, including loopback trust.
    async fn server_access_policy(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<ServerAccessPolicyType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .server_access_policy_for_actor(actor)
            .map(ServerAccessPolicyType::from)
            .map_err(to_graphql_error)
    }
}

#[derive(Default)]
pub struct ClientsMutation;

#[Object]
impl ClientsMutation {
    /// Public: records this client as pending (or approves it outright on first run
    /// or trusted loopback) and returns its pairing code.
    async fn request_client_authorization(
        &self,
        ctx: &Context<'_>,
        input: ClientAuthorizationInput,
    ) -> async_graphql::Result<ClientAuthorizationRequestType> {
        let api = app_context(ctx);
        let client = request_client(ctx);
        let outcome = api
            .app
            .request_client_authorization_with_action(
                request_action(ctx),
                ClientAuthorizationRequestCommand {
                    client_device_id: input.client_device_id,
                    name: input.name,
                    platform: input.platform,
                    request_is_remote: request_actor(ctx).request_is_remote,
                    request_is_local: client.request_is_local,
                    remote_address: client.remote_address.clone(),
                    presented_token: client.presented_token.clone(),
                },
            )
            .map_err(to_graphql_error)?;
        set_client_cookie_for(ctx, &outcome);
        Ok(outcome.into())
    }

    async fn approve_client(
        &self,
        ctx: &Context<'_>,
        id: Option<String>,
        pairing_code: Option<String>,
    ) -> async_graphql::Result<AuthorizedClientType> {
        let selector = match (id, pairing_code) {
            (Some(id), _) => ClientSelector::Id(parse_client_id(&id)?),
            (None, Some(code)) => ClientSelector::PairingCode(code),
            (None, None) => {
                return Err(to_graphql_error(ClientAuthorizationError::MissingSelector));
            }
        };
        let api = app_context(ctx);
        api.app
            .approve_client_with_action(request_action(ctx), request_actor(ctx), selector)
            .map(AuthorizedClientType::from)
            .map_err(to_graphql_error)
    }

    async fn deny_client(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<AuthorizedClientType> {
        let api = app_context(ctx);
        api.app
            .deny_client_with_action(
                request_action(ctx),
                request_actor(ctx),
                ClientSelector::Id(parse_client_id(&id)?),
            )
            .map(AuthorizedClientType::from)
            .map_err(to_graphql_error)
    }

    async fn revoke_client(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<AuthorizedClientType> {
        let api = app_context(ctx);
        api.app
            .revoke_client_with_action(
                request_action(ctx),
                request_actor(ctx),
                ClientSelector::Id(parse_client_id(&id)?),
            )
            .map(AuthorizedClientType::from)
            .map_err(to_graphql_error)
    }

    /// Owner only.
    async fn set_server_access_policy(
        &self,
        ctx: &Context<'_>,
        input: ServerAccessPolicyInput,
    ) -> async_graphql::Result<ServerIdentityType> {
        let api = app_context(ctx);
        api.app
            .set_server_access_policy_with_action(
                request_action(ctx),
                request_actor(ctx),
                ServerAccessPolicyUpdate {
                    account_creation_allowed: input.account_creation_allowed,
                    trust_loopback_clients: input.trust_loopback_clients,
                },
                request_client(ctx).client.as_ref().map(|client| client.id),
            )
            .map_err(to_graphql_error)?;
        api.app
            .server_identity()
            .map(ServerIdentityType::from)
            .map_err(to_graphql_error)
    }
}

fn parse_client_id(value: &str) -> async_graphql::Result<Uuid> {
    Uuid::from_str(value.trim())
        .map_err(|_| to_graphql_error(ClientAuthorizationError::NotFound))
}

pub(crate) fn set_client_cookie_for(ctx: &Context<'_>, outcome: &ClientAuthorizationOutcome) {
    if let Some(token) = outcome.client_token.as_deref() {
        response_cookies(ctx).push(client_token_cookie(token, request_metadata(ctx).is_https));
    }
}

pub fn client_token_cookie(token: &str, is_https: bool) -> String {
    let secure = if is_https { "; Secure" } else { "" };
    format!(
        "{CLIENT_TOKEN_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={CLIENT_TOKEN_COOKIE_MAX_AGE_SECS}{secure}"
    )
}
