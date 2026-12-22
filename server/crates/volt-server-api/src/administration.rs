//! GraphQL for the server settings pages: library sharing, account removal, the
//! server's name, links to other VOLT servers, API keys, play statistics and how far
//! the guided setup got.

use std::str::FromStr;
use std::sync::Arc;

use async_graphql::{Context, Enum, InputObject, Json, Object, SimpleObject};
use serde_json::json;
use volt_model::identity::ids::{LibraryId, PlaybackSessionId, UserId};
use volt_server_core::api_keys::model::ApiKey;
use volt_server_core::app::{ServerLink, SetupGuide, SetupStep};
use volt_server_core::identity::service::library_access::UserLibraryAccess;
use volt_server_core::operations::model::PlayStatistics;

use crate::context::{app_context, request_action, request_actor};
use crate::identity::links::home_network_host;
use crate::identity::mutation::to_graphql_error;
use crate::operations::types::PlayReportType;
use crate::sync_play_compat::SyncPlayHub;

/// Which libraries an account can watch. `libraryIds` is empty when
/// `allLibraries` is true.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "UserLibraryAccess")]
pub struct UserLibraryAccessType {
    pub user_id: String,
    pub all_libraries: bool,
    pub library_ids: Vec<String>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(name = "UserLibraryAccessInput")]
pub struct UserLibraryAccessInput {
    /// Every library, including ones added later.
    pub all_libraries: bool,
    #[graphql(default)]
    pub library_ids: Vec<String>,
}

impl UserLibraryAccessInput {
    pub fn parse(self) -> async_graphql::Result<UserLibraryAccess> {
        if self.all_libraries {
            return Ok(UserLibraryAccess::All);
        }
        let ids = self
            .library_ids
            .iter()
            .map(|id| LibraryId::from_str(id.trim()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_graphql_error)?;
        Ok(UserLibraryAccess::selected(ids))
    }
}

fn library_access_type(user_id: UserId, access: &UserLibraryAccess) -> UserLibraryAccessType {
    UserLibraryAccessType {
        user_id: user_id.to_string(),
        all_libraries: access.is_all(),
        library_ids: access.library_ids(),
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ServerLink")]
pub struct ServerLinkType {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct ServerLinkInput {
    pub name: String,
    pub url: String,
}

fn server_link_types(links: Vec<ServerLink>) -> Vec<ServerLinkType> {
    links
        .into_iter()
        .map(|link| ServerLinkType { name: link.name, url: link.url })
        .collect()
}

/// An API key as listed: the secret itself is only returned when it is created.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ApiKey")]
pub struct ApiKeyType {
    pub id: String,
    pub app_name: String,
    /// The last four characters, enough to tell keys apart.
    pub hint: String,
    pub created_at_ms: String,
    pub last_activity_at_ms: String,
}

impl From<&ApiKey> for ApiKeyType {
    fn from(key: &ApiKey) -> Self {
        let tail = key.access_token.chars().rev().take(4).collect::<Vec<_>>();
        Self {
            id: key.id.to_string(),
            app_name: key.app_name.clone(),
            hint: tail.into_iter().rev().collect(),
            created_at_ms: key.created_at.0.to_string(),
            last_activity_at_ms: key.last_activity_at.0.to_string(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct CreatedApiKey {
    pub key: ApiKeyType,
    pub access_token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "SetupStep", remote = "SetupStep")]
pub enum SetupStepType {
    Name,
    Libraries,
    Artwork,
    RemoteAccess,
    People,
    Devices,
}

/// How far the guided setup got.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "SetupGuide")]
pub struct SetupGuideType {
    /// Whether anyone has opened it yet.
    pub started: bool,
    pub finished: bool,
    /// Steps someone moved past, done or skipped.
    pub visited: Vec<SetupStepType>,
    /// This computer's address on the home network, when it can tell.
    pub home_network_host: Option<String>,
}

impl From<Option<SetupGuide>> for SetupGuideType {
    fn from(guide: Option<SetupGuide>) -> Self {
        let started = guide.is_some();
        let guide = guide.unwrap_or_default();
        Self {
            started,
            finished: guide.finished,
            visited: guide.visited.into_iter().map(SetupStepType::from).collect(),
            home_network_host: home_network_host(),
        }
    }
}

fn parse_user_id(value: &str) -> async_graphql::Result<UserId> {
    UserId::from_str(value.trim()).map_err(to_graphql_error)
}

pub(crate) fn load_library_access(
    ctx: &Context<'_>,
    user_id: &str,
) -> async_graphql::Result<UserLibraryAccessType> {
    let user_id = parse_user_id(user_id)?;
    app_context(ctx)
        .app
        .user_library_access(request_actor(ctx), user_id)
        .map(|access| library_access_type(user_id, &access))
        .map_err(to_graphql_error)
}

#[derive(Default)]
pub struct AdministrationQuery;

#[Object]
impl AdministrationQuery {
    async fn user_library_access(
        &self,
        ctx: &Context<'_>,
        user_id: String,
    ) -> async_graphql::Result<UserLibraryAccessType> {
        load_library_access(ctx, &user_id)
    }

    async fn server_links(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ServerLinkType>> {
        app_context(ctx)
            .app
            .server_links(request_actor(ctx))
            .map(server_link_types)
            .map_err(to_graphql_error)
    }

    async fn setup_guide(&self, ctx: &Context<'_>) -> async_graphql::Result<SetupGuideType> {
        app_context(ctx)
            .app
            .setup_guide(request_actor(ctx))
            .map(SetupGuideType::from)
            .map_err(to_graphql_error)
    }

    async fn api_keys(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ApiKeyType>> {
        app_context(ctx)
            .app
            .api_keys(request_actor(ctx))
            .map(|keys| keys.iter().map(ApiKeyType::from).collect())
            .map_err(to_graphql_error)
    }

    /// Plays per day and the most played titles, people, devices and stream types.
    #[graphql(deprecation = "Use `playReport`, which has a typed answer.")]
    async fn play_statistics(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 30)] days: u32,
        #[graphql(default = 0)] utc_offset_minutes: i32,
    ) -> async_graphql::Result<Json<PlayStatistics>> {
        app_context(ctx)
            .app
            .play_statistics(request_actor(ctx), days, utc_offset_minutes)
            .map(Json)
            .map_err(to_graphql_error)
    }

    /// Plays per day and the most played titles, people, devices and stream types.
    async fn play_report(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 30)] days: u32,
        #[graphql(default = 0)] utc_offset_minutes: i32,
    ) -> async_graphql::Result<PlayReportType> {
        Ok(self
            .play_statistics(ctx, days, utc_offset_minutes)
            .await?
            .0
            .into())
    }
}

#[derive(Default)]
pub struct AdministrationMutation;

#[Object]
impl AdministrationMutation {
    async fn set_user_library_access(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        access: UserLibraryAccessInput,
    ) -> async_graphql::Result<UserLibraryAccessType> {
        let user_id = parse_user_id(&user_id)?;
        app_context(ctx)
            .app
            .set_user_library_access_with_action(
                request_action(ctx),
                request_actor(ctx),
                user_id,
                access.parse()?,
            )
            .map(|access| library_access_type(user_id, &access))
            .map_err(to_graphql_error)
    }

    /// Permanently removes an account with its history, playlists and sign-ins.
    /// The owner and the last administrator cannot be removed.
    async fn delete_user(&self, ctx: &Context<'_>, user_id: String) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .delete_user_with_action(
                request_action(ctx),
                request_actor(ctx),
                parse_user_id(&user_id)?,
            )
            .map(|removed| removed.is_some())
            .map_err(to_graphql_error)
    }

    /// Stops someone's stream. The message, if any, is shown on their screen.
    async fn stop_stream(
        &self,
        ctx: &Context<'_>,
        playback_session_id: String,
        message: Option<String>,
    ) -> async_graphql::Result<bool> {
        let stopped = app_context(ctx)
            .app
            .stop_stream_with_action(
                request_action(ctx),
                request_actor(ctx),
                PlaybackSessionId::from_str(playback_session_id.trim()).map_err(to_graphql_error)?,
                message.as_deref(),
            )
            .map_err(to_graphql_error)?;
        // Tell the player now; otherwise it finds out at its next progress report.
        ctx.data_unchecked::<Arc<SyncPlayHub>>().send_to_session(
            stopped.session.auth_session_id,
            &json!({
                "MessageType": "VoltStreamStopped",
                "Data": {
                    "PlaybackSessionId": stopped.session.id.to_string(),
                    "Reason": stopped.reason,
                },
            }),
        );
        Ok(true)
    }

    async fn set_server_name(&self, ctx: &Context<'_>, name: String) -> async_graphql::Result<String> {
        let app = &app_context(ctx).app;
        app.set_server_name(request_actor(ctx), &name)
            .and_then(|()| app.server_identity())
            .map(|identity| identity.name)
            .map_err(to_graphql_error)
    }

    async fn save_server_links(
        &self,
        ctx: &Context<'_>,
        links: Vec<ServerLinkInput>,
    ) -> async_graphql::Result<Vec<ServerLinkType>> {
        let links = links
            .into_iter()
            .map(|link| ServerLink { name: link.name, url: link.url })
            .collect();
        app_context(ctx)
            .app
            .save_server_links(request_actor(ctx), links)
            .map(server_link_types)
            .map_err(to_graphql_error)
    }

    /// Saves progress through the guided setup. Anything left out stays as it is.
    async fn update_setup_guide(
        &self,
        ctx: &Context<'_>,
        visited: Option<SetupStepType>,
        finished: Option<bool>,
    ) -> async_graphql::Result<SetupGuideType> {
        app_context(ctx)
            .app
            .update_setup_guide(request_actor(ctx), visited.map(SetupStep::from), finished)
            .map(|guide| SetupGuideType::from(Some(guide)))
            .map_err(to_graphql_error)
    }

    async fn create_api_key(
        &self,
        ctx: &Context<'_>,
        app_name: String,
    ) -> async_graphql::Result<CreatedApiKey> {
        app_context(ctx)
            .app
            .create_api_key(request_actor(ctx), &app_name)
            .map(|key| CreatedApiKey {
                key: ApiKeyType::from(&key),
                access_token: key.access_token,
            })
            .map_err(to_graphql_error)
    }

    async fn revoke_api_key(&self, ctx: &Context<'_>, id: String) -> async_graphql::Result<bool> {
        let app = &app_context(ctx).app;
        let actor = request_actor(ctx);
        let keys = app.api_keys(actor).map_err(to_graphql_error)?;
        let Some(key) = keys.iter().find(|key| key.id.to_string() == id) else {
            return Ok(false);
        };
        app.delete_api_key(actor, &key.access_token)
            .map(|()| true)
            .map_err(to_graphql_error)
    }
}
