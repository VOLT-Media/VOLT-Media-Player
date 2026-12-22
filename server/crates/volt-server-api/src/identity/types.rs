use async_graphql::{ComplexObject, Context, Enum, InputObject, SimpleObject};
use volt_model::identity::ids::DeviceId;

use crate::context::{app_context, request_actor};
use crate::devices::types::DeviceType;
use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum RoleType {
    Anonymous,
    User,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AssignableRoleType {
    User,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum GlobalEntitlementType {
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
    LibraryWatchAll,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum LibraryActionType {
    Browse,
    Play,
    Download,
    MetadataManage,
    DeleteContent,
    Manage,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum DeviceActionType {
    Use,
    Manage,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum SessionActionType {
    View,
    Control,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AuthProviderType {
    LocalPassword,
    DeviceCode,
    SessionToken,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AuthenticationMethodType {
    LocalPassword,
    RefreshToken,
    SessionToken,
    System,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct UserType {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub disabled: bool,
    pub role: RoleType,
    pub policy: UserPolicyType,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct ViewerType {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub disabled: bool,
    pub role: RoleType,
    pub policy: UserPolicyType,
    pub access: ViewerAccessType,
    pub session: Option<SessionType>,
    pub device: Option<DeviceType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct UserPolicyType {
    pub remote_access_allowed: bool,
    pub playback_allowed: bool,
    pub download_allowed: bool,
    pub transcoding_allowed: bool,
    pub max_active_sessions: Option<i32>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct ViewerAccessType {
    pub global: Vec<GlobalEntitlementType>,
    pub libraries: Vec<LibraryAccessType>,
    pub devices: Vec<DeviceAccessType>,
    pub sessions: Vec<SessionAccessType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct LibraryAccessType {
    pub library_id: String,
    pub actions: Vec<LibraryActionType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DeviceAccessType {
    pub device_id: String,
    pub actions: Vec<DeviceActionType>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SessionAccessType {
    pub session_id: String,
    pub actions: Vec<SessionActionType>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct SessionType {
    pub id: String,
    pub user_id: String,
    pub device_id: String,
    pub authentication: AuthenticationMethodType,
    pub last_seen_at_ms: String,
    pub revoked: bool,
}

#[ComplexObject]
impl SessionType {
    async fn device(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<DeviceType>> {
        let device_id = parse_device_id(&self.device_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let device = api
            .app
            .session_device(
                actor,
                self.user_id
                    .parse()
                    .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
                device_id,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(device.map(DeviceType::from))
    }
}

#[ComplexObject]
impl UserType {
    async fn profile_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<AccountProfileSettingsType> {
        app_context(ctx).app.account_profile_settings(request_actor(ctx),self.id.parse().map_err(|e:uuid::Error|async_graphql::Error::new(e.to_string()))?).map(Into::into).map_err(super::mutation::to_graphql_error)
    }

    /// Whether this account owns the server. The owner is always an admin
    /// and cannot be demoted, disabled or deleted.
    async fn is_owner(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        is_owner(ctx, &self.id)
    }

    /// Whether this account uses two-step verification.
    async fn two_step_enabled(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .account_authenticator_enabled(
                request_actor(ctx),
                self.id
                    .parse()
                    .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
            )
            .map_err(super::mutation::to_graphql_error)
    }

    /// The single sign-on account that is connected, if any. Requires permission to see users.
    async fn single_sign_on_account(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        app_context(ctx)
            .app
            .user_single_sign_on(
                request_actor(ctx),
                self.id
                    .parse()
                    .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
            )
            .map(|account| account.map(|account| account.label))
            .map_err(super::mutation::to_graphql_error)
    }

    /// Which libraries this account can watch. Requires permission to see users.
    async fn library_access(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<crate::administration::UserLibraryAccessType> {
        crate::administration::load_library_access(ctx, &self.id)
    }
}

#[ComplexObject]
impl ViewerType {
    async fn profile_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<AccountProfileSettingsType> {
        app_context(ctx).app.account_profile_settings(request_actor(ctx),self.id.parse().map_err(|e:uuid::Error|async_graphql::Error::new(e.to_string()))?).map(Into::into).map_err(super::mutation::to_graphql_error)
    }

    /// Whether the signed-in account is the current server owner.
    async fn is_owner(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        is_owner(ctx, &self.id)
    }
}

fn is_owner(ctx: &Context<'_>, user_id: &str) -> async_graphql::Result<bool> {
    let owner = app_context(ctx)
        .app
        .owner_user_id()
        .map_err(|error| async_graphql::Error::new(error.to_string()))?;
    Ok(owner.is_some_and(|owner| owner.to_string() == user_id))
}

fn parse_device_id(value: &str) -> async_graphql::Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum SessionEventKindType {
    Started,
    Refreshed,
    Revoked,
    UserSessionsRevoked,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SessionEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: SessionEventKindType,
    pub user_id: String,
    pub session_id: Option<String>,
    pub session: Option<SessionType>,
    pub revoked_session_count: Option<i32>,
    pub except_session_id: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SessionEventFilterInput {
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub current_session_only: Option<bool>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SessionEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<SessionEventFilterInput>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct SessionAuthenticationPayloadType {
    pub viewer: ViewerType,
    pub session: SessionType,
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at_ms: String,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct BrowserSessionPayloadType {
    pub viewer: ViewerType,
    pub access: ViewerAccessType,
    pub session: SessionType,
    pub access_token: String,
    pub access_token_expires_at_ms: String,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct OwnerBootstrapStatusType {
    pub allowed: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct DeviceRegistrationInput {
    pub client_device_id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct SignInInput {
    pub two_factor_code: Option<String>,
    pub pin: Option<String>,
    pub username: String,
    pub password: String,
    pub device: DeviceRegistrationInput,
}

#[derive(Debug, Clone, InputObject)]
pub struct BootstrapOwnerInput {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub device: DeviceRegistrationInput,
}

#[derive(Debug, Clone, InputObject)]
pub struct CreateAccountInput {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub device: DeviceRegistrationInput,
}

/// Admin-created account. `role` defaults to `USER`; only admins may create
/// another admin.
#[derive(Debug, Clone, InputObject)]
pub struct CreateUserInput {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub role: Option<AssignableRoleType>,
    /// Libraries the account can watch. Every library when left out.
    pub library_access: Option<crate::administration::UserLibraryAccessInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct RefreshSessionInput {
    pub pin: Option<String>,
    pub refresh_token: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserPolicyInput {
    pub user_id: String,
    pub remote_access_allowed: bool,
    pub playback_allowed: bool,
    pub download_allowed: bool,
    pub transcoding_allowed: bool,
    pub max_active_sessions: Option<i32>,
}

#[derive(Debug, Clone, InputObject)]
pub struct ChangeMyPasswordInput {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserPasswordInput {
    pub require_password_change: Option<bool>,
    pub user_id: String,
    pub new_password: String,
}

impl From<volt_model::identity::access::Role> for RoleType {
    fn from(value: volt_model::identity::access::Role) -> Self {
        match value {
            volt_model::identity::access::Role::Anonymous => Self::Anonymous,
            volt_model::identity::access::Role::User => Self::User,
            volt_model::identity::access::Role::Operator => Self::Operator,
            volt_model::identity::access::Role::Admin => Self::Admin,
        }
    }
}

impl From<volt_model::identity::access::AssignableRole> for AssignableRoleType {
    fn from(value: volt_model::identity::access::AssignableRole) -> Self {
        match value {
            volt_model::identity::access::AssignableRole::User => Self::User,
            volt_model::identity::access::AssignableRole::Operator => Self::Operator,
            volt_model::identity::access::AssignableRole::Admin => Self::Admin,
        }
    }
}

impl From<AssignableRoleType> for volt_model::identity::access::AssignableRole {
    fn from(value: AssignableRoleType) -> Self {
        match value {
            AssignableRoleType::User => Self::User,
            AssignableRoleType::Operator => Self::Operator,
            AssignableRoleType::Admin => Self::Admin,
        }
    }
}

impl From<volt_model::identity::access::GlobalEntitlement> for GlobalEntitlementType {
    fn from(value: volt_model::identity::access::GlobalEntitlement) -> Self {
        match value {
            volt_model::identity::access::GlobalEntitlement::UsersRead => Self::UsersRead,
            volt_model::identity::access::GlobalEntitlement::UsersManage => Self::UsersManage,
            volt_model::identity::access::GlobalEntitlement::ApiKeysManage => Self::ApiKeysManage,
            volt_model::identity::access::GlobalEntitlement::LibraryAdmin => Self::LibraryAdmin,
            volt_model::identity::access::GlobalEntitlement::CollectionsManageAny => {
                Self::CollectionsManageAny
            }
            volt_model::identity::access::GlobalEntitlement::SessionsViewAny => {
                Self::SessionsViewAny
            }
            volt_model::identity::access::GlobalEntitlement::SessionsControlAny => {
                Self::SessionsControlAny
            }
            volt_model::identity::access::GlobalEntitlement::PlaybackControlAny => {
                Self::PlaybackControlAny
            }
            volt_model::identity::access::GlobalEntitlement::DevicesViewAny => Self::DevicesViewAny,
            volt_model::identity::access::GlobalEntitlement::DevicesManageAny => {
                Self::DevicesManageAny
            }
            volt_model::identity::access::GlobalEntitlement::NotificationsManageAny => {
                Self::NotificationsManageAny
            }
            volt_model::identity::access::GlobalEntitlement::MetadataManageAny => {
                Self::MetadataManageAny
            }
            volt_model::identity::access::GlobalEntitlement::ArtworkManageAny => {
                Self::ArtworkManageAny
            }
            volt_model::identity::access::GlobalEntitlement::SubtitlesManageAny => {
                Self::SubtitlesManageAny
            }
            volt_model::identity::access::GlobalEntitlement::LyricsManageAny => {
                Self::LyricsManageAny
            }
            volt_model::identity::access::GlobalEntitlement::TrickplayManageAny => {
                Self::TrickplayManageAny
            }
            volt_model::identity::access::GlobalEntitlement::PluginsManage => Self::PluginsManage,
            volt_model::identity::access::GlobalEntitlement::OperationsRead => Self::OperationsRead,
            volt_model::identity::access::GlobalEntitlement::OperationsManage => {
                Self::OperationsManage
            }
            volt_model::identity::access::GlobalEntitlement::BackupsManage => Self::BackupsManage,
            volt_model::identity::access::GlobalEntitlement::ServerLifecycleManage => {
                Self::ServerLifecycleManage
            }
            volt_model::identity::access::GlobalEntitlement::LibraryWatchAll => {
                Self::LibraryWatchAll
            }
        }
    }
}

impl From<volt_model::identity::access::LibraryAction> for LibraryActionType {
    fn from(value: volt_model::identity::access::LibraryAction) -> Self {
        match value {
            volt_model::identity::access::LibraryAction::Browse => Self::Browse,
            volt_model::identity::access::LibraryAction::Play => Self::Play,
            volt_model::identity::access::LibraryAction::Download => Self::Download,
            volt_model::identity::access::LibraryAction::MetadataManage => Self::MetadataManage,
            volt_model::identity::access::LibraryAction::DeleteContent => Self::DeleteContent,
            volt_model::identity::access::LibraryAction::Manage => Self::Manage,
        }
    }
}

impl From<volt_model::identity::access::DeviceAction> for DeviceActionType {
    fn from(value: volt_model::identity::access::DeviceAction) -> Self {
        match value {
            volt_model::identity::access::DeviceAction::Use => Self::Use,
            volt_model::identity::access::DeviceAction::Manage => Self::Manage,
        }
    }
}

impl From<volt_model::identity::access::SessionAction> for SessionActionType {
    fn from(value: volt_model::identity::access::SessionAction) -> Self {
        match value {
            volt_model::identity::access::SessionAction::View => Self::View,
            volt_model::identity::access::SessionAction::Control => Self::Control,
        }
    }
}

impl From<volt_model::identity::auth::AuthProvider> for AuthProviderType {
    fn from(value: volt_model::identity::auth::AuthProvider) -> Self {
        match value {
            volt_model::identity::auth::AuthProvider::LocalPassword => Self::LocalPassword,
            volt_model::identity::auth::AuthProvider::DeviceCode => Self::DeviceCode,
            volt_model::identity::auth::AuthProvider::SessionToken => Self::SessionToken,
        }
    }
}

impl From<volt_model::identity::session::AuthenticationMethod> for AuthenticationMethodType {
    fn from(value: volt_model::identity::session::AuthenticationMethod) -> Self {
        match value {
            volt_model::identity::session::AuthenticationMethod::LocalPassword => {
                Self::LocalPassword
            }
            volt_model::identity::session::AuthenticationMethod::RefreshToken => Self::RefreshToken,
            volt_model::identity::session::AuthenticationMethod::SessionToken => Self::SessionToken,
            volt_model::identity::session::AuthenticationMethod::System => Self::System,
        }
    }
}

impl From<volt_model::identity::policy::UserPolicy> for UserPolicyType {
    fn from(value: volt_model::identity::policy::UserPolicy) -> Self {
        Self {
            remote_access_allowed: value.remote_access_allowed,
            playback_allowed: value.playback_allowed,
            download_allowed: value.download_allowed,
            transcoding_allowed: value.transcoding_allowed,
            max_active_sessions: value.max_active_sessions.map(|value| value as i32),
        }
    }
}

impl From<volt_model::identity::user::UserAccount> for UserType {
    fn from(value: volt_model::identity::user::UserAccount) -> Self {
        Self {
            id: value.profile.id.to_string(),
            username: value.profile.username,
            display_name: value.profile.display_name,
            disabled: value.profile.disabled,
            role: RoleType::from(value.profile.role),
            policy: UserPolicyType::from(value.policy),
        }
    }
}

impl ViewerType {
    pub fn new(
        viewer: volt_model::identity::user::UserAccount,
        access: volt_model::identity::access::ViewerAccess,
    ) -> Self {
        Self {
            id: viewer.profile.id.to_string(),
            username: viewer.profile.username,
            display_name: viewer.profile.display_name,
            disabled: viewer.profile.disabled,
            role: RoleType::from(viewer.profile.role),
            policy: UserPolicyType::from(viewer.policy),
            access: ViewerAccessType::from(access),
            session: None,
            device: None,
        }
    }

    pub fn with_session(mut self, session: Option<SessionType>) -> Self {
        self.session = session;
        self
    }

    pub fn with_device(mut self, device: Option<DeviceType>) -> Self {
        self.device = device;
        self
    }
}

impl From<volt_model::identity::access::ViewerAccess> for ViewerAccessType {
    fn from(value: volt_model::identity::access::ViewerAccess) -> Self {
        Self {
            global: value
                .global
                .into_iter()
                .map(GlobalEntitlementType::from)
                .collect(),
            libraries: value
                .libraries
                .into_iter()
                .map(|access| LibraryAccessType {
                    library_id: access.library_id.to_string(),
                    actions: access
                        .actions
                        .into_iter()
                        .map(LibraryActionType::from)
                        .collect(),
                })
                .collect(),
            devices: value
                .devices
                .into_iter()
                .map(|access| DeviceAccessType {
                    device_id: access.device_id.to_string(),
                    actions: access
                        .actions
                        .into_iter()
                        .map(DeviceActionType::from)
                        .collect(),
                })
                .collect(),
            sessions: value
                .sessions
                .into_iter()
                .map(|access| SessionAccessType {
                    session_id: access.session_id.to_string(),
                    actions: access
                        .actions
                        .into_iter()
                        .map(SessionActionType::from)
                        .collect(),
                })
                .collect(),
        }
    }
}

impl From<volt_model::identity::session::SessionSummary> for SessionType {
    fn from(value: volt_model::identity::session::SessionSummary) -> Self {
        Self {
            id: value.id.to_string(),
            user_id: value.user_id.to_string(),
            device_id: value.device_id.to_string(),
            authentication: AuthenticationMethodType::from(value.authentication_method),
            last_seen_at_ms: value.last_seen_at.0.to_string(),
            revoked: value.revoked,
        }
    }
}

impl From<volt_model::identity::session::SessionAuthenticationPayload>
    for SessionAuthenticationPayloadType
{
    fn from(value: volt_model::identity::session::SessionAuthenticationPayload) -> Self {
        let session = SessionType::from(value.session);
        Self {
            viewer: ViewerType::new(value.viewer, value.access).with_session(Some(session.clone())),
            session,
            access_token: value.access_token,
            refresh_token: value.refresh_token,
            access_token_expires_at_ms: value.access_token_expires_at.0.to_string(),
        }
    }
}

impl From<volt_model::identity::session::SessionAuthenticationPayload>
    for BrowserSessionPayloadType
{
    fn from(value: volt_model::identity::session::SessionAuthenticationPayload) -> Self {
        let access = ViewerAccessType::from(value.access.clone());
        let session = SessionType::from(value.session);
        Self {
            viewer: ViewerType::new(value.viewer, value.access).with_session(Some(session.clone())),
            access,
            session,
            access_token: value.access_token,
            access_token_expires_at_ms: value.access_token_expires_at.0.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AgeGroupType { Adult, OlderTeen, YoungerTeen, Kid }
impl From<AgeGroupType> for volt_server_core::identity::profile::AgeGroup {
    fn from(v:AgeGroupType)->Self {match v { AgeGroupType::Adult=>Self::Adult,AgeGroupType::OlderTeen=>Self::OlderTeen,AgeGroupType::YoungerTeen=>Self::YoungerTeen,AgeGroupType::Kid=>Self::Kid }}
}
impl From<volt_server_core::identity::profile::AgeGroup> for AgeGroupType {
    fn from(v:volt_server_core::identity::profile::AgeGroup)->Self {use volt_server_core::identity::profile::AgeGroup; match v { AgeGroup::Adult=>Self::Adult,AgeGroup::OlderTeen=>Self::OlderTeen,AgeGroup::YoungerTeen=>Self::YoungerTeen,AgeGroup::Kid=>Self::Kid }}
}
#[derive(Debug, Clone, SimpleObject)]
pub struct AccountProfileSettingsType { pub age_group:AgeGroupType, pub max_uk_age:Option<i32>, pub hide_unrated:bool, pub pin_enabled:bool }
impl From<volt_server_core::identity::profile::ProfileSettings> for AccountProfileSettingsType {
 fn from(v:volt_server_core::identity::profile::ProfileSettings)->Self { Self{age_group:v.age_group.into(),max_uk_age:v.rule.maximum.map(i32::from),hide_unrated:v.rule.hide_unrated,pin_enabled:v.pin_enabled} }
}
#[derive(InputObject)]
pub struct SetAccountProfileInput { pub user_id:String, pub age_group:AgeGroupType, pub max_uk_age:Option<i32>, pub hide_unrated:Option<bool>, pub new_pin:Option<String>, pub remove_pin:Option<bool> }
