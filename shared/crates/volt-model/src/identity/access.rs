use serde::{Deserialize, Serialize};

use crate::identity::ids::{DeviceId, LibraryId, SessionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Anonymous,
    User,
    Operator,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::User => "user",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignableRole {
    User,
    Operator,
    Admin,
}

impl AssignableRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }
}

impl From<AssignableRole> for Role {
    fn from(value: AssignableRole) -> Self {
        match value {
            AssignableRole::User => Self::User,
            AssignableRole::Operator => Self::Operator,
            AssignableRole::Admin => Self::Admin,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalEntitlement {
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
    /// Browse, play and download from every library, including ones added later.
    LibraryWatchAll,
}

impl GlobalEntitlement {
    pub fn all() -> Vec<Self> {
        vec![
            Self::UsersRead,
            Self::UsersManage,
            Self::ApiKeysManage,
            Self::LibraryAdmin,
            Self::CollectionsManageAny,
            Self::SessionsViewAny,
            Self::SessionsControlAny,
            Self::PlaybackControlAny,
            Self::DevicesViewAny,
            Self::DevicesManageAny,
            Self::NotificationsManageAny,
            Self::MetadataManageAny,
            Self::ArtworkManageAny,
            Self::SubtitlesManageAny,
            Self::LyricsManageAny,
            Self::TrickplayManageAny,
            Self::PluginsManage,
            Self::OperationsRead,
            Self::OperationsManage,
            Self::BackupsManage,
            Self::ServerLifecycleManage,
            Self::LibraryWatchAll,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::UsersRead => "users_read",
            Self::UsersManage => "users_manage",
            Self::ApiKeysManage => "api_keys_manage",
            Self::LibraryAdmin => "library_admin",
            Self::CollectionsManageAny => "collections_manage_any",
            Self::SessionsViewAny => "sessions_view_any",
            Self::SessionsControlAny => "sessions_control_any",
            Self::PlaybackControlAny => "playback_control_any",
            Self::DevicesViewAny => "devices_view_any",
            Self::DevicesManageAny => "devices_manage_any",
            Self::NotificationsManageAny => "notifications_manage_any",
            Self::MetadataManageAny => "metadata_manage_any",
            Self::ArtworkManageAny => "artwork_manage_any",
            Self::SubtitlesManageAny => "subtitles_manage_any",
            Self::LyricsManageAny => "lyrics_manage_any",
            Self::TrickplayManageAny => "trickplay_manage_any",
            Self::PluginsManage => "plugins_manage",
            Self::OperationsRead => "operations_read",
            Self::OperationsManage => "operations_manage",
            Self::BackupsManage => "backups_manage",
            Self::ServerLifecycleManage => "server_lifecycle_manage",
            Self::LibraryWatchAll => "library_watch_all",
        }
    }

    pub fn is_supported(self) -> bool {
        matches!(
            self,
            Self::UsersRead
                | Self::UsersManage
                | Self::LibraryAdmin
                | Self::SessionsViewAny
                | Self::SessionsControlAny
                | Self::PlaybackControlAny
                | Self::DevicesViewAny
                | Self::DevicesManageAny
                | Self::NotificationsManageAny
                | Self::MetadataManageAny
                | Self::OperationsRead
                | Self::OperationsManage
                | Self::BackupsManage
                | Self::ServerLifecycleManage
                | Self::LibraryWatchAll
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedResourceKind {
    Library,
    Device,
    Session,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAction {
    Browse,
    Play,
    Download,
    MetadataManage,
    DeleteContent,
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceAction {
    Use,
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAction {
    View,
    Control,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ViewerAccess {
    pub global: Vec<GlobalEntitlement>,
    pub libraries: Vec<LibraryAccess>,
    pub devices: Vec<DeviceAccess>,
    pub sessions: Vec<SessionAccess>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryAccess {
    pub library_id: LibraryId,
    pub actions: Vec<LibraryAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAccess {
    pub device_id: DeviceId,
    pub actions: Vec<DeviceAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAccess {
    pub session_id: SessionId,
    pub actions: Vec<SessionAction>,
}
