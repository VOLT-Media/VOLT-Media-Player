use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;
use std::str::FromStr;

use async_graphql::{Context, Enum, InputObject, Object, SimpleObject};
use uuid::Uuid;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_server_core::clients::model::ClientAuthorizationRequestCommand;
use volt_server_core::identity::links::{
    AcceptInviteCommand, AccountLink, AccountLinkError, AccountLinkKind, AccountLinkPreview,
    CreateInviteCommand, CreatedAccountLink, InviteLibraries,
};
use volt_server_core::identity::model::DeviceRegistration;

use crate::context::{app_context, request_action, request_actor, request_client};
use crate::identity::clients::{DateTimeScalar, set_client_cookie_for};
use crate::identity::mutation::{push_browser_session_cookies, to_graphql_error};
use crate::identity::types::{
    BrowserSessionPayloadType, DeviceRegistrationInput, SessionAuthenticationPayloadType,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(name = "AccountLinkKind")]
pub enum AccountLinkKindType {
    Invite,
    PasswordReset,
}

impl From<AccountLinkKind> for AccountLinkKindType {
    fn from(value: AccountLinkKind) -> Self {
        match value {
            AccountLinkKind::Invite => Self::Invite,
            AccountLinkKind::PasswordReset => Self::PasswordReset,
        }
    }
}

/// An invitation or password reset link, as administrators see it.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "AccountLink")]
pub struct AccountLinkType {
    id: String,
    kind: AccountLinkKindType,
    label: Option<String>,
    /// The account a password reset link is for.
    user_id: Option<String>,
    all_libraries: bool,
    library_ids: Vec<String>,
    max_uses: u32,
    used_count: u32,
    created_at: DateTimeScalar,
    expires_at: DateTimeScalar,
}

impl From<AccountLink> for AccountLinkType {
    fn from(link: AccountLink) -> Self {
        let (all_libraries, library_ids) = match link.libraries {
            InviteLibraries::All => (true, Vec::new()),
            InviteLibraries::Selected(ids) => {
                (false, ids.iter().map(ToString::to_string).collect())
            }
        };
        Self {
            id: link.id.to_string(),
            kind: link.kind.into(),
            label: link.label,
            user_id: link.user_id.map(|id| id.to_string()),
            all_libraries,
            library_ids,
            max_uses: link.max_uses,
            used_count: link.used_count,
            created_at: DateTimeScalar(link.created_at),
            expires_at: DateTimeScalar(link.expires_at),
        }
    }
}

/// A new link. `token` is returned once and cannot be read again.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "CreatedAccountLink")]
pub struct CreatedAccountLinkType {
    link: AccountLinkType,
    token: String,
    /// This computer's address on the home network, for building a link when the
    /// administrator's own page is open as `localhost`.
    home_network_host: Option<String>,
}

impl From<CreatedAccountLink> for CreatedAccountLinkType {
    fn from(created: CreatedAccountLink) -> Self {
        Self {
            link: created.link.into(),
            token: created.token,
            home_network_host: home_network_host(),
        }
    }
}

/// The address this computer would use to reach the wider network. Connecting a UDP
/// socket only picks a route; nothing is sent. Inside a container that is usually an
/// address only the host can reach, which would be worse than none.
pub(crate) fn home_network_host() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(address) if address.is_private() && !(in_container() && is_container_bridge(address)) => {
            Some(address.to_string())
        }
        _ => None,
    }
}

fn in_container() -> bool {
    ["/.dockerenv", "/run/.containerenv"]
        .iter()
        .any(|marker| Path::new(marker).exists())
}

/// Docker hands out 172.16.0.0/12 and Podman 10.88.0.0/16 unless told otherwise.
fn is_container_bridge(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    (first == 172 && (16..32).contains(&second)) || (first == 10 && second == 88)
}

/// What the person holding a link sees before using it.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "AccountLinkPreview")]
pub struct AccountLinkPreviewType {
    kind: AccountLinkKindType,
    server_name: String,
    /// Display name of the administrator who made the link.
    created_by: Option<String>,
    /// The account being recovered. Only set for password reset links.
    username: Option<String>,
    expires_at: DateTimeScalar,
}

impl AccountLinkPreviewType {
    fn new(preview: AccountLinkPreview, server_name: String) -> Self {
        Self {
            kind: preview.kind.into(),
            server_name,
            created_by: preview.created_by,
            username: preview.username,
            expires_at: DateTimeScalar(preview.expires_at),
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct CreateInviteInput {
    /// A note for administrators, such as who the invite is for.
    pub label: Option<String>,
    /// 1 to 720 hours. Defaults to 7 days.
    pub expires_in_hours: Option<u32>,
    /// 1 to 25 people. Defaults to 1.
    pub max_uses: Option<u32>,
    /// Shares every library the server has when the invite is accepted.
    #[graphql(default)]
    pub all_libraries: bool,
    /// The libraries to share when `allLibraries` is false.
    #[graphql(default)]
    pub library_ids: Vec<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct AcceptInviteInput {
    pub token: String,
    pub username: String,
    /// Defaults to the username.
    pub display_name: Option<String>,
    pub password: String,
    pub device: DeviceRegistrationInput,
}

#[derive(Default)]
pub struct AccountLinksQuery;

#[Object]
impl AccountLinksQuery {
    /// Public: describes the link behind `token`, or null once it has expired, was
    /// used up or was deleted.
    async fn account_link(
        &self,
        ctx: &Context<'_>,
        token: String,
    ) -> async_graphql::Result<Option<AccountLinkPreviewType>> {
        let app = &app_context(ctx).app;
        let Some(preview) = app.account_link_preview(&token).map_err(to_graphql_error)? else {
            return Ok(None);
        };
        let server_name = app.server_identity().map_err(to_graphql_error)?.name;
        Ok(Some(AccountLinkPreviewType::new(preview, server_name)))
    }

    /// Admin: invitations and password reset links, newest first.
    async fn account_links(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<AccountLinkType>> {
        app_context(ctx)
            .app
            .account_links(request_actor(ctx))
            .map(|links| links.into_iter().map(Into::into).collect())
            .map_err(to_graphql_error)
    }
}

#[derive(Default)]
pub struct AccountLinksMutation;

#[Object]
impl AccountLinksMutation {
    /// Admin: creates an invitation to make a standard account.
    async fn create_invite(
        &self,
        ctx: &Context<'_>,
        input: CreateInviteInput,
    ) -> async_graphql::Result<CreatedAccountLinkType> {
        const DEFAULT_LIFETIME_HOURS: u32 = 7 * 24;
        let libraries = if input.all_libraries {
            InviteLibraries::All
        } else {
            InviteLibraries::Selected(
                input
                    .library_ids
                    .iter()
                    .map(|id| LibraryId::from_str(id))
                    .collect::<Result<_, _>>()
                    .map_err(to_graphql_error)?,
            )
        };
        app_context(ctx)
            .app
            .create_invite_with_action(
                request_action(ctx),
                request_actor(ctx),
                CreateInviteCommand {
                    label: input.label,
                    expires_in_hours: input.expires_in_hours.unwrap_or(DEFAULT_LIFETIME_HOURS),
                    max_uses: input.max_uses.unwrap_or(1),
                    libraries,
                },
            )
            .map(Into::into)
            .map_err(to_graphql_error)
    }

    /// Admin: creates a one-time link that lets a user choose a new password. It
    /// replaces any earlier link for the same user. Lasts 24 hours by default.
    async fn create_password_reset_link(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        expires_in_hours: Option<u32>,
    ) -> async_graphql::Result<CreatedAccountLinkType> {
        app_context(ctx)
            .app
            .create_password_reset_link_with_action(
                request_action(ctx),
                request_actor(ctx),
                UserId::from_str(&user_id).map_err(to_graphql_error)?,
                expires_in_hours.unwrap_or(24),
            )
            .map(Into::into)
            .map_err(to_graphql_error)
    }

    /// Admin: stops a link from working. False when it was already gone.
    async fn delete_account_link(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .delete_account_link_with_action(
                request_action(ctx),
                request_actor(ctx),
                Uuid::parse_str(&id).map_err(to_graphql_error)?,
            )
            .map_err(to_graphql_error)
    }

    /// Public: creates the invited account, approves this device and signs in.
    async fn accept_invite(
        &self,
        ctx: &Context<'_>,
        input: AcceptInviteInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        accept_invite_session(ctx, input).map(SessionAuthenticationPayloadType::from)
    }

    /// Public: `acceptInvite` for browsers, which keep their session in cookies.
    async fn accept_invite_browser(
        &self,
        ctx: &Context<'_>,
        input: AcceptInviteInput,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let payload = accept_invite_session(ctx, input)?;
        push_browser_session_cookies(ctx, &payload, None);
        Ok(BrowserSessionPayloadType::from(payload))
    }

    /// Public: sets a new password through a reset link, approves this device and
    /// ends the account's other sessions. Returns the username to sign in with.
    async fn reset_password_with_link(
        &self,
        ctx: &Context<'_>,
        token: String,
        new_password: String,
        device: DeviceRegistrationInput,
    ) -> async_graphql::Result<String> {
        let app = &app_context(ctx).app;
        let link = app.account_link_preview(&token).map_err(to_graphql_error)?;
        if link.is_none_or(|link| link.kind != AccountLinkKind::PasswordReset) {
            return Err(to_graphql_error(AccountLinkError::Unavailable));
        }
        approve_linked_device(ctx, &token, device)?;
        app.reset_password_with_link(
            request_action(ctx),
            &token,
            &new_password,
            request_actor(ctx).request_is_remote,
        )
        .map_err(to_graphql_error)
    }
}

fn accept_invite_session(
    ctx: &Context<'_>,
    input: AcceptInviteInput,
) -> async_graphql::Result<volt_model::identity::session::SessionAuthenticationPayload> {
    let app = &app_context(ctx).app;
    let command = AcceptInviteCommand {
        token: input.token,
        username: input.username,
        display_name: input.display_name.unwrap_or_default(),
        password: input.password,
    };
    app.validate_invite(&command).map_err(to_graphql_error)?;
    let device = approve_linked_device(ctx, &command.token, input.device)?;
    app.accept_invite_with_action(
        request_action(ctx),
        command,
        device,
        request_actor(ctx).request_is_remote,
    )
    .map_err(to_graphql_error)
}

/// The device behind this request, approved by the link when it was not already.
fn approve_linked_device(
    ctx: &Context<'_>,
    token: &str,
    device: DeviceRegistrationInput,
) -> async_graphql::Result<DeviceRegistration> {
    let request = request_client(ctx);
    let client_device_id = match &request.client {
        Some(client) => client.client_device_id.clone(),
        None => {
            let outcome = app_context(ctx)
                .app
                .authorize_client_with_account_link(
                    request_action(ctx),
                    token,
                    ClientAuthorizationRequestCommand {
                        client_device_id: device.client_device_id,
                        name: device.name.clone(),
                        platform: device.platform.clone(),
                        request_is_remote: request_actor(ctx).request_is_remote,
                        request_is_local: request.request_is_local,
                        remote_address: request.remote_address.clone(),
                        presented_token: request.presented_token.clone(),
                    },
                )
                .map_err(to_graphql_error)?;
            set_client_cookie_for(ctx, &outcome);
            outcome.client.client_device_id
        }
    };
    Ok(DeviceRegistration {
        client_device_id,
        name: device.name,
        platform: device.platform,
    })
}
