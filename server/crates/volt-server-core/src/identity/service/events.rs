use super::*;

impl IdentityService {
    pub fn record_user_bootstrapped_event(&self, user: &UserProfile) -> Result<EventEnvelope> {
        self.store.append_event(
            USER_BOOTSTRAPPED_TOPIC,
            &UserBootstrapped { user: user.clone() },
        )
    }

    pub fn record_user_created_event(&self, user: &UserProfile) -> Result<EventEnvelope> {
        self.store
            .append_event(USER_CREATED_TOPIC, &UserCreated { user: user.clone() })
    }

    pub fn record_user_updated_event(&self, user: &UserProfile) -> Result<EventEnvelope> {
        self.store
            .append_event(USER_UPDATED_TOPIC, &UserUpdated { user: user.clone() })
    }

    pub fn record_user_deleted_event(&self, user: &UserProfile) -> Result<EventEnvelope> {
        self.store
            .append_event(USER_DELETED_TOPIC, &UserDeleted { user: user.clone() })
    }

    pub fn record_user_policy_updated_event(
        &self,
        user_id: UserId,
        policy: &UserPolicy,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            USER_POLICY_UPDATED_TOPIC,
            &UserPolicyUpdated {
                user_id,
                policy: policy.clone(),
            },
        )
    }

    pub fn record_password_changed_event(&self, user_id: UserId) -> Result<EventEnvelope> {
        self.store
            .append_event(PASSWORD_CHANGED_TOPIC, &PasswordChanged { user_id })
    }

    pub fn record_jwt_signing_key_rotated_event(
        &self,
        rotated_by_user_id: Option<UserId>,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            JWT_SIGNING_KEY_ROTATED_TOPIC,
            &JwtSigningKeyRotated { rotated_by_user_id },
        )
    }

    pub fn record_user_sessions_revoked_event(
        &self,
        user_id: UserId,
        revoked_session_count: u32,
        except_session_id: Option<SessionId>,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            USER_SESSIONS_REVOKED_TOPIC,
            &UserSessionsRevoked {
                user_id,
                revoked_session_count,
                except_session_id,
            },
        )
    }

    pub fn record_session_started_event(
        &self,
        authenticated: &AuthenticatedActor,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            SESSION_STARTED_TOPIC,
            &SessionStarted {
                viewer: authenticated.session.viewer.profile.clone(),
                session: authenticated.session.session.clone(),
            },
        )
    }

    pub fn record_session_refreshed_event(
        &self,
        authenticated: &AuthenticatedActor,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            SESSION_REFRESHED_TOPIC,
            &SessionRefreshed {
                user_id: authenticated.session.viewer.profile.id,
                session: authenticated.session.session.clone(),
            },
        )
    }

    pub fn record_session_revoked_event(
        &self,
        user_id: UserId,
        session_id: SessionId,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            SESSION_REVOKED_TOPIC,
            &SessionRevoked {
                user_id,
                session_id,
            },
        )
    }

    pub fn record_global_entitlement_granted_event(
        &self,
        command: &GrantGlobalEntitlementCommand,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            GLOBAL_ENTITLEMENT_GRANTED_TOPIC,
            &GlobalEntitlementGranted {
                user_id: command.user_id,
                entitlement: command.entitlement,
            },
        )
    }

    pub fn record_scoped_entitlement_granted_event(
        &self,
        command: &GrantScopedEntitlementCommand,
    ) -> Result<EventEnvelope> {
        self.store.append_event(
            SCOPED_ENTITLEMENT_GRANTED_TOPIC,
            &ScopedEntitlementGranted {
                user_id: command.user_id,
                resource_id: command.resource_id.clone(),
                entitlement: match &command.entitlement {
                    ScopedEntitlement::Library(value) => ScopedEntitlementValue::Library(*value),
                    ScopedEntitlement::Device(value) => ScopedEntitlementValue::Device(*value),
                    ScopedEntitlement::Session(value) => ScopedEntitlementValue::Session(*value),
                },
            },
        )
    }
}
