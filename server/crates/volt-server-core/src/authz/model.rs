use std::collections::HashMap;

use thiserror::Error;
use volt_model::identity::access::{
    DeviceAction, GlobalEntitlement, LibraryAction, Role, SessionAction, ViewerAccess,
};
use volt_model::identity::ids::{DeviceId, LibraryId, SessionId};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::SessionSummary;
use volt_model::identity::user::{UserAccount, UserProfile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorContext {
    pub user: Option<UserProfile>,
    pub session: Option<SessionSummary>,
    pub role: Role,
    pub global_entitlements: Vec<GlobalEntitlement>,
    pub library_entitlements: HashMap<LibraryId, Vec<LibraryAction>>,
    pub device_entitlements: HashMap<DeviceId, Vec<DeviceAction>>,
    pub session_entitlements: HashMap<SessionId, Vec<SessionAction>>,
    pub request_is_remote: bool,
    pub remote_access_allowed: bool,
    pub playback_allowed: bool,
    pub download_allowed: bool,
    pub transcoding_allowed: bool,
    pub actor_disabled: bool,
    pub active_session_count: u32,
    pub max_active_sessions: Option<u32>,
    pub is_system: bool,
}

impl ActorContext {
    pub fn anonymous(request_is_remote: bool) -> Self {
        Self {
            user: None,
            session: None,
            role: Role::Anonymous,
            global_entitlements: Vec::new(),
            library_entitlements: HashMap::new(),
            device_entitlements: HashMap::new(),
            session_entitlements: HashMap::new(),
            request_is_remote,
            remote_access_allowed: false,
            playback_allowed: false,
            download_allowed: false,
            transcoding_allowed: false,
            actor_disabled: false,
            active_session_count: 0,
            max_active_sessions: None,
            is_system: false,
        }
    }

    pub fn system() -> Self {
        Self {
            role: Role::Admin,
            global_entitlements: GlobalEntitlement::all(),
            request_is_remote: false,
            remote_access_allowed: true,
            playback_allowed: true,
            download_allowed: true,
            transcoding_allowed: true,
            actor_disabled: false,
            active_session_count: 0,
            max_active_sessions: None,
            is_system: true,
            ..Self::anonymous(false)
        }
    }

    pub fn user_id(&self) -> Option<volt_model::identity::ids::UserId> {
        self.user.as_ref().map(|user| user.id)
    }

    pub fn session_id(&self) -> Option<SessionId> {
        self.session.as_ref().map(|session| session.id)
    }

    pub fn device_id(&self) -> Option<DeviceId> {
        self.session.as_ref().map(|session| session.device_id)
    }

    pub fn viewer_access(&self) -> ViewerAccess {
        let mut libraries: Vec<_> = self
            .library_entitlements
            .iter()
            .map(
                |(library_id, actions)| volt_model::identity::access::LibraryAccess {
                    library_id: *library_id,
                    actions: actions.clone(),
                },
            )
            .collect();
        libraries.sort_by_key(|access| access.library_id.to_string());

        let mut devices: Vec<_> = self
            .device_entitlements
            .iter()
            .map(
                |(device_id, actions)| volt_model::identity::access::DeviceAccess {
                    device_id: *device_id,
                    actions: actions.clone(),
                },
            )
            .collect();
        devices.sort_by_key(|access| access.device_id.to_string());

        let mut sessions: Vec<_> = self
            .session_entitlements
            .iter()
            .map(
                |(session_id, actions)| volt_model::identity::access::SessionAccess {
                    session_id: *session_id,
                    actions: actions.clone(),
                },
            )
            .collect();
        sessions.sort_by_key(|access| access.session_id.to_string());

        ViewerAccess {
            // Clients deserialize this list strictly and ask the server which
            // libraries exist, so the watch-all grant stays server-side.
            global: self
                .global_entitlements
                .iter()
                .copied()
                .filter(|entitlement| *entitlement != GlobalEntitlement::LibraryWatchAll)
                .collect(),
            libraries,
            devices,
            sessions,
        }
    }

    pub fn user_policy(&self) -> UserPolicy {
        UserPolicy {
            remote_access_allowed: self.remote_access_allowed,
            playback_allowed: self.playback_allowed,
            download_allowed: self.download_allowed,
            transcoding_allowed: self.transcoding_allowed,
            max_active_sessions: self.max_active_sessions,
        }
    }

    pub fn user_account(&self) -> Option<UserAccount> {
        self.user.clone().map(|profile| UserAccount {
            profile,
            policy: self.user_policy(),
        })
    }

    pub fn is_authenticated(&self) -> bool {
        self.user.is_some() && self.session.is_some()
    }

    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin || self.is_system
    }

    pub fn has_global(&self, entitlement: GlobalEntitlement) -> bool {
        self.global_entitlements.contains(&entitlement)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthorizationAction {
    UsersRead,
    UsersManage,
    LibraryBrowse,
    LibraryPlay,
    LibraryDownload,
    LibraryMetadataManage,
    LibraryDeleteContent,
    LibraryManage,
    SessionsView,
    SessionsControl,
    DevicesView,
    DevicesManage,
    NotificationsManage,
    PlaybackControl,
    OperationsRead,
    OperationsManage,
    BackupsManage,
    ServerLifecycleManage,
    PluginsManage,
}

impl AuthorizationAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UsersRead => "users_read",
            Self::UsersManage => "users_manage",
            Self::LibraryBrowse => "library_browse",
            Self::LibraryPlay => "library_play",
            Self::LibraryDownload => "library_download",
            Self::LibraryMetadataManage => "library_metadata_manage",
            Self::LibraryDeleteContent => "library_delete_content",
            Self::LibraryManage => "library_manage",
            Self::SessionsView => "sessions_view",
            Self::SessionsControl => "sessions_control",
            Self::DevicesView => "devices_view",
            Self::DevicesManage => "devices_manage",
            Self::NotificationsManage => "notifications_manage",
            Self::PlaybackControl => "playback_control",
            Self::OperationsRead => "operations_read",
            Self::OperationsManage => "operations_manage",
            Self::BackupsManage => "backups_manage",
            Self::ServerLifecycleManage => "server_lifecycle_manage",
            Self::PluginsManage => "plugins_manage",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizationResource {
    Server,
    Library(LibraryId),
    Device(DeviceId),
    Session(SessionId),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AuthorizationError {
    #[error("authentication required")]
    AuthenticationRequired,
    #[error("session has been revoked")]
    SessionRevoked,
    #[error("user is disabled")]
    UserDisabled,
    #[error("remote access is not allowed")]
    RemoteAccessDenied,
    #[error("playback is not allowed")]
    PlaybackDenied,
    #[error("download is not allowed")]
    DownloadDenied,
    #[error("maximum active sessions exceeded")]
    TooManyActiveSessions,
    #[error("forbidden")]
    Forbidden,
}

pub type AuthorizationResult<T> = Result<T, AuthorizationError>;
