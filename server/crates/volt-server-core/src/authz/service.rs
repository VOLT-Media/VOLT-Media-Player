use std::str::FromStr;

use anyhow::{Result, anyhow};
use cedar_policy::{Authorizer, Context, Decision, EntityUid, PolicySet, Request};
use volt_model::identity::access::{
    DeviceAction, GlobalEntitlement, LibraryAction, Role, SessionAction,
};
use volt_model::identity::ids::{DeviceId, LibraryId, SessionId, UserId};

use crate::authz::model::{
    ActorContext, AuthorizationAction, AuthorizationError, AuthorizationResource,
    AuthorizationResult,
};

#[derive(Debug)]
pub struct AuthorizationService {
    authorizer: Authorizer,
    policy_set: PolicySet,
}

impl AuthorizationService {
    pub fn new() -> Result<Self> {
        Ok(Self {
            authorizer: Authorizer::new(),
            policy_set: PolicySet::from_str(include_str!("policies/default.cedar"))
                .map_err(|error| anyhow!("failed to load Cedar policies: {error}"))?,
        })
    }

    pub fn ensure_authenticated(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        if actor.is_system {
            return Ok(());
        }

        if actor.user.is_none() || actor.session.is_none() {
            return Err(AuthorizationError::AuthenticationRequired);
        }

        if actor.actor_disabled {
            return Err(AuthorizationError::UserDisabled);
        }

        if actor
            .session
            .as_ref()
            .is_some_and(|session| session.revoked)
        {
            return Err(AuthorizationError::SessionRevoked);
        }

        if actor.request_is_remote && !actor.remote_access_allowed {
            return Err(AuthorizationError::RemoteAccessDenied);
        }

        Ok(())
    }

    pub fn can_read_users(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::UsersRead,
            AuthorizationResource::Server,
        )
    }

    pub fn can_manage_users(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::UsersManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_read_operations(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::OperationsRead,
            AuthorizationResource::Server,
        )
    }

    pub fn can_manage_operations(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::OperationsManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_manage_backups(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::BackupsManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_manage_configuration(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::ServerLifecycleManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_manage_plugins(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::PluginsManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_browse_library(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if self.has_library_action(actor, library_id, LibraryAction::Browse) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryBrowse,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_manage_library(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if self.has_library_action(actor, library_id, LibraryAction::Manage) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryManage,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_manage_library_roots(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryManage,
            AuthorizationResource::Server,
        )
    }

    pub fn can_play_library(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if !actor.playback_allowed {
            return Err(AuthorizationError::PlaybackDenied);
        }
        if self.has_library_action(actor, library_id, LibraryAction::Play) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryPlay,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_download_library(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if !actor.download_allowed {
            return Err(AuthorizationError::DownloadDenied);
        }
        if self.has_library_action(actor, library_id, LibraryAction::Download) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryDownload,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_manage_library_metadata(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if self.has_library_action(actor, library_id, LibraryAction::MetadataManage) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryMetadataManage,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_delete_library_content(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if self.has_library_action(actor, library_id, LibraryAction::DeleteContent) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::LibraryDeleteContent,
            AuthorizationResource::Library(library_id),
        )
    }

    pub fn can_view_device(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if actor.device_id().is_some_and(|owned| owned == device_id) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::DevicesView,
            AuthorizationResource::Device(device_id),
        )
    }

    pub fn can_manage_device(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if actor.device_id().is_some_and(|owned| owned == device_id)
            && self.has_device_action(actor, device_id, DeviceAction::Manage)
        {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::DevicesManage,
            AuthorizationResource::Device(device_id),
        )
    }

    pub fn can_manage_notification_endpoint(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if actor.device_id().is_some_and(|owned| owned == device_id) {
            return Ok(());
        }
        if self.has_device_action(actor, device_id, DeviceAction::Manage) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::NotificationsManage,
            AuthorizationResource::Device(device_id),
        )
    }

    pub fn can_view_session(
        &self,
        actor: &ActorContext,
        session_id: SessionId,
        session_user_id: UserId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if actor
            .user_id()
            .is_some_and(|user_id| user_id == session_user_id)
        {
            return Ok(());
        }
        if self.has_session_action(actor, session_id, SessionAction::View) {
            return Ok(());
        }
        if self.has_session_action(actor, session_id, SessionAction::Control) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::SessionsView,
            AuthorizationResource::Session(session_id),
        )
    }

    pub fn can_control_session(
        &self,
        actor: &ActorContext,
        session_id: SessionId,
        session_user_id: UserId,
    ) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if actor
            .user_id()
            .is_some_and(|user_id| user_id == session_user_id)
        {
            return Ok(());
        }
        if self.has_session_action(actor, session_id, SessionAction::Control) {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::SessionsControl,
            AuthorizationResource::Session(session_id),
        )
    }

    pub fn can_start_playback(&self, actor: &ActorContext) -> AuthorizationResult<()> {
        self.ensure_authenticated(actor)?;
        if !actor.playback_allowed {
            return Err(AuthorizationError::PlaybackDenied);
        }
        if actor.session.is_some() {
            return Ok(());
        }
        self.allow_global_or_role(
            actor,
            AuthorizationAction::PlaybackControl,
            AuthorizationResource::Server,
        )
    }

    fn has_library_action(
        &self,
        actor: &ActorContext,
        library_id: LibraryId,
        action: LibraryAction,
    ) -> bool {
        actor
            .library_entitlements
            .get(&library_id)
            .is_some_and(|actions| actions.contains(&action))
    }

    fn has_device_action(
        &self,
        actor: &ActorContext,
        device_id: DeviceId,
        action: DeviceAction,
    ) -> bool {
        actor
            .device_entitlements
            .get(&device_id)
            .is_some_and(|actions| actions.contains(&action))
    }

    fn has_session_action(
        &self,
        actor: &ActorContext,
        session_id: SessionId,
        action: SessionAction,
    ) -> bool {
        actor
            .session_entitlements
            .get(&session_id)
            .is_some_and(|actions| actions.contains(&action))
    }

    fn allow_global_or_role(
        &self,
        actor: &ActorContext,
        action: AuthorizationAction,
        resource: AuthorizationResource,
    ) -> AuthorizationResult<()> {
        if actor.is_system {
            return Ok(());
        }

        let role_allowed = self
            .evaluate_cedar_principal(actor.role, action, &resource)
            .unwrap_or(false);
        if role_allowed {
            return Ok(());
        }

        if actor
            .global_entitlements
            .iter()
            .copied()
            .any(|entitlement| {
                self.evaluate_cedar_entitlement(entitlement, action, &resource)
                    .unwrap_or(false)
            })
        {
            return Ok(());
        }

        Err(AuthorizationError::Forbidden)
    }

    fn evaluate_cedar_principal(
        &self,
        role: Role,
        action: AuthorizationAction,
        resource: &AuthorizationResource,
    ) -> Result<bool> {
        let principal = parse_uid(&format!("Role::\"{}\"", role.as_str()))?;
        self.evaluate(principal, action, resource)
    }

    fn evaluate_cedar_entitlement(
        &self,
        entitlement: GlobalEntitlement,
        action: AuthorizationAction,
        resource: &AuthorizationResource,
    ) -> Result<bool> {
        let principal = parse_uid(&format!("GlobalEntitlement::\"{}\"", entitlement.as_str()))?;
        self.evaluate(principal, action, resource)
    }

    fn evaluate(
        &self,
        principal: EntityUid,
        action: AuthorizationAction,
        resource: &AuthorizationResource,
    ) -> Result<bool> {
        let request = Request::new(
            principal,
            parse_uid(&format!("Action::\"{}\"", action.as_str()))?,
            resource_uid(resource)?,
            Context::empty(),
            None,
        )?;
        let response = self.authorizer.is_authorized(
            &request,
            &self.policy_set,
            &cedar_policy::Entities::empty(),
        );
        Ok(matches!(response.decision(), Decision::Allow))
    }
}

fn parse_uid(text: &str) -> Result<EntityUid> {
    EntityUid::from_str(text).map_err(|error| anyhow!("invalid Cedar entity uid {text}: {error}"))
}

fn resource_uid(resource: &AuthorizationResource) -> Result<EntityUid> {
    match resource {
        AuthorizationResource::Server => parse_uid("Server::\"volt\""),
        AuthorizationResource::Library(library_id) => {
            parse_uid(&format!("Library::\"{}\"", library_id.0))
        }
        AuthorizationResource::Device(device_id) => {
            parse_uid(&format!("Device::\"{}\"", device_id.0))
        }
        AuthorizationResource::Session(session_id) => {
            parse_uid(&format!("Session::\"{}\"", session_id.0))
        }
    }
}
