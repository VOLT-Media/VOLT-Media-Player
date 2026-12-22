//! Password-less sign-in for a device whose pairing code an already signed-in
//! user approved (Jellyfin "Quick Connect"). The approving session proves the
//! user's identity, so no password, PIN or second factor is asked again; the
//! new session is still subject to the user's policy (disabled, remote access,
//! session limit).

use anyhow::Result;
use serde_json::json;
use volt_model::identity::events::{SESSION_STARTED_TOPIC, SessionStarted};
use volt_model::identity::ids::UserId;
use volt_model::identity::session::AuthenticationMethod;

use super::{AuthenticatedActor, IdentityService, SignInActionCommit, authenticator};
use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef,
};
use crate::identity::model::{DeviceRegistration, IdentityAuthError, StoredUser};
use crate::identity::persistence::IdentityStore;
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};

use super::tokens::refresh_token_hash;

/// How somebody without a password in hand proved who they are.
pub(super) struct Proof {
    /// Named in the activity log.
    pub method: &'static str,
    /// The PIN revision that was just checked, or `None` when no PIN is needed.
    pub pin_revision: Option<i64>,
    /// The two-step code they entered, or `None` when no second step is needed.
    pub second_step: Option<Option<String>>,
}

impl IdentityService {
    pub fn sign_in_approved_device(
        &self,
        action_context: &ActionContext,
        user_id: UserId,
        device: DeviceRegistration,
        request_is_remote: bool,
    ) -> Result<ActionCommit<AuthenticatedActor>> {
        let stored_user = self
            .store
            .find_user_by_id(user_id)?
            .ok_or(IdentityAuthError::InvalidCredentials)?;
        self.ensure_session_allowed(&stored_user, request_is_remote)?;
        self.start_proven_session(
            action_context,
            stored_user,
            device,
            request_is_remote,
            Proof {
                method: "quick_connect",
                // The approving user already unlocked their profile elsewhere.
                pin_revision: None,
                second_step: None,
            },
        )
    }

    /// Starts a session without a password. The caller has already checked that the
    /// account may have one.
    pub(super) fn start_proven_session(
        &self,
        action_context: &ActionContext,
        stored_user: StoredUser,
        device: DeviceRegistration,
        request_is_remote: bool,
        proof: Proof,
    ) -> Result<ActionCommit<AuthenticatedActor>> {
        self.jwt_signing_key()?;

        let service = self.clone();
        let store = self.store.clone();
        let action_context = action_context.clone();
        let tx_stored_user = stored_user.clone();
        let commit = self.store.with_transaction(move |transaction| {
            let service = service.clone();
            let store = store.clone();
            let action_context = action_context.clone();
            let device = device.clone();
            let stored_user = tx_stored_user.clone();
            let second_step = proof.second_step.clone();
            let (method, pin_revision) = (proof.method, proof.pin_revision);
            Box::pin(async move {
                if let Some(code) = second_step
                    && let Err(error) = authenticator::verify(
                        transaction,
                        stored_user.user.id,
                        code.as_deref(),
                        authenticator::Purpose::Login,
                    )
                    .await?
                {
                    // Committed, so that wrong codes count towards the lock.
                    return Ok(Err(error));
                }
                let device_id = store.upsert_device_in(transaction, &device).await?;
                let session = store
                    .create_session_in(
                        transaction,
                        stored_user.user.id,
                        device_id,
                        AuthenticationMethod::SessionToken,
                    )
                    .await?;
                let token_bundle = service.issue_token_bundle(&stored_user.user, &session)?;
                let (refresh_token_id, refresh_token_hash) =
                    refresh_token_hash(&token_bundle.refresh_token)?;
                store
                    .store_refresh_token_in(
                        transaction,
                        &refresh_token_id,
                        session.id,
                        &refresh_token_hash,
                        service
                            .refresh_token_expires_at(session.last_seen_at, session.last_seen_at)?,
                    )
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    SESSION_STARTED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(SessionStarted {
                        viewer: stored_user.user.clone(),
                        session: session.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "sign_in".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: AuditActorRef::authenticated(
                            stored_user.user.id,
                            Some(session.id),
                            Some(session.device_id),
                            stored_user.user.role,
                            request_is_remote,
                        ),
                        resource: Some(AuditResourceRef {
                            kind: "session".to_string(),
                            id: session.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({ "authentication_method": method }),
                    },
                )
                .await?;
                IdentityStore::activate_profile_in(
                    transaction,
                    stored_user.user.id,
                    session.device_id,
                    pin_revision,
                )
                .await?;
                Ok(Ok(SignInActionCommit {
                    session,
                    token_bundle,
                    primary_event: event,
                }))
            })
        })??;

        let actor =
            self.actor_for_session(stored_user, commit.session.clone(), request_is_remote)?;
        Ok(ActionCommit::new(
            AuthenticatedActor {
                session: self.authenticated_session(&actor, commit.token_bundle)?,
                actor,
            },
            commit.primary_event,
        ))
    }
}
