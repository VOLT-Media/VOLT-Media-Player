use std::net::SocketAddr;

use async_graphql::{Context, Enum, InputObject, Json, Object};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header::CACHE_CONTROL};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use volt_server_core::remote_access::ProbeReply;
use volt_server_core::remote_access::model::{
    RemoteAccessMode, RemoteAccessRequest, RemoteAccessStatus,
};

use crate::context::{app_context, request_action, request_actor};
use crate::schema::{ApiState, forwarded_client_ip, is_https_request};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "RemoteAccessMode")]
pub enum RemoteAccessModeType {
    Off,
    PrivateNetwork,
    Automatic,
    OwnCertificate,
    Proxy,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "RemoteAccessInput")]
pub struct RemoteAccessInputType {
    pub mode: RemoteAccessModeType,
    pub address: Option<String>,
    pub local_port: Option<u16>,
    pub public_port: Option<u16>,
    #[graphql(default = true)]
    pub open_router_port: bool,
    pub certificate_path: Option<String>,
    pub key_path: Option<String>,
}

impl From<RemoteAccessInputType> for RemoteAccessRequest {
    fn from(input: RemoteAccessInputType) -> Self {
        Self {
            mode: match input.mode {
                RemoteAccessModeType::Off => RemoteAccessMode::Off,
                RemoteAccessModeType::PrivateNetwork => RemoteAccessMode::PrivateNetwork,
                RemoteAccessModeType::Automatic => RemoteAccessMode::Automatic,
                RemoteAccessModeType::OwnCertificate => RemoteAccessMode::OwnCertificate,
                RemoteAccessModeType::Proxy => RemoteAccessMode::Proxy,
            },
            address: input.address,
            local_port: input.local_port,
            public_port: input.public_port,
            open_router_port: input.open_router_port,
            certificate_path: input.certificate_path,
            key_path: input.key_path,
        }
    }
}

#[derive(Default)]
pub struct RemoteAccessQuery;

#[Object]
impl RemoteAccessQuery {
    /// How this server is reached from outside the home. Owner only.
    async fn remote_access(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Json<RemoteAccessStatus>> {
        app_context(ctx)
            .app
            .remote_access_status(request_actor(ctx))
            .map(Json)
            .map_err(to_graphql_error)
    }
}

#[derive(Default)]
pub struct RemoteAccessMutation;

#[Object]
impl RemoteAccessMutation {
    /// Saves how the server is reached and starts setting it up. Follow the progress
    /// with the `remoteAccess` query.
    async fn configure_remote_access(
        &self,
        ctx: &Context<'_>,
        input: RemoteAccessInputType,
    ) -> async_graphql::Result<Json<RemoteAccessStatus>> {
        app_context(ctx)
            .app
            .configure_remote_access(request_action(ctx), request_actor(ctx), input.into())
            .map(Json)
            .map_err(to_graphql_error)
    }

    async fn test_remote_access(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Json<RemoteAccessStatus>> {
        app_context(ctx)
            .app
            .test_remote_access(request_actor(ctx))
            .map(Json)
            .map_err(to_graphql_error)
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}

/// Answers the server's own test request, and only while that test runs.
pub(crate) async fn probe_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    if !state.app.remote_access_service().expects_probe(&code) {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        [(CACHE_CONTROL, "no-store")],
        axum::Json(probe_reply(&headers)),
    )
        .into_response()
}

/// Judges the headers, not the peer address: a proxy can be on another device at home,
/// and a visit to the home's own address can truly come from inside it.
fn probe_reply(headers: &HeaderMap) -> ProbeReply {
    ProbeReply {
        visitor_hidden: forwarded_client_ip(headers).is_none(),
        https: is_https_request(headers),
    }
}

/// Runs after proxied peers are resolved, so it sees the visitor and not the proxy.
pub(crate) async fn note_visit(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(ConnectInfo(peer)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
        state
            .app
            .remote_access_service()
            .note_visit(peer.ip(), is_https_request(request.headers()));
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(headers: &[(&'static str, &'static str)]) -> ProbeReply {
        probe_reply(
            &headers
                .iter()
                .map(|(name, value)| {
                    (
                        axum::http::HeaderName::from_static(name),
                        axum::http::HeaderValue::from_static(value),
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn a_proxy_that_hides_visitors_is_noticed_wherever_it_runs() {
        assert!(reply(&[]).visitor_hidden);
        assert!(reply(&[("x-forwarded-proto", "https")]).visitor_hidden);
        assert!(!reply(&[("x-forwarded-for", "8.8.4.4")]).visitor_hidden);
        // The server visits its own address, so the proxy may well report a home address.
        assert!(!reply(&[("x-forwarded-for", "192.168.1.20")]).visitor_hidden);
        assert!(!reply(&[("x-real-ip", "8.8.4.4")]).visitor_hidden);
    }
}
