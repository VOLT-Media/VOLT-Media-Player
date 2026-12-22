//! What single sign-on does to VOLT accounts: joining, and starting a session once the
//! provider has vouched for somebody. Every rule for a password sign-in still applies.

use super::library_access::{UserLibraryAccess, write_library_access_in};
use super::quick_connect::Proof;
use super::*;
use crate::identity::model::DeviceRegistration;
use crate::persistence::sql::runtime::SqlArg;
use crate::single_sign_on::{Identity, connect_in, random_secret};

const MAX_USERNAME_TRIES: u32 = 100;

impl IdentityService {
    pub(crate) fn has_password(&self, user_id: UserId) -> Result<bool> {
        self.store.has_password(user_id)
    }

    /// Makes a standard account for somebody who came from the provider, and connects
    /// the two. The account has no password until its owner sets one with a reset link.
    pub(crate) fn join_with_single_sign_on(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        provider: &str,
        identity: &Identity,
        access: UserLibraryAccess,
    ) -> Result<ActionCommit<UserProfile>> {
        let username = self.free_username(identity)?;
        let user = UserProfile {
            id: UserId::new(),
            display_name: identity
                .name
                .as_deref()
                .map_or_else(|| username.clone(), |name| shortened(name, MAX_USERNAME_CHARS)),
            username,
            role: Role::User,
            disabled: false,
        };
        // Nobody knows this one, so it can't be used to sign in.
        let password_hash = hash_secret(&random_secret())?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let (provider, identity) = (provider.to_string(), identity.clone());
        let commit = self.store.with_transaction(move |tx| {
            let store = store.clone();
            let user = user.clone();
            let password_hash = password_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let (provider, identity) = (provider.clone(), identity.clone());
            let access = access.clone();
            Box::pin(async move {
                store
                    .create_user_in(tx, &user, &password_hash, &UserPolicy::default())
                    .await?;
                tx.execute(
                    "UPDATE password_credentials SET has_password = 0 WHERE user_id = {}",
                    &[SqlArg::Text(user.id.to_string())],
                )
                .await?;
                connect_in(tx, &provider, &identity, user.id).await?;
                write_library_access_in(tx, user.id, &access).await?;
                let event = insert_event_log_row_tx(
                    tx,
                    USER_CREATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserCreated { user: user.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "join_with_single_sign_on".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "username": user.username,
                            "display_name": user.display_name,
                            "all_libraries": access.is_all(),
                            "library_ids": access.library_ids(),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(user, event))
            })
        })?;
        self.refresh_cached_password_credential(commit.value.id)?;
        Ok(commit)
    }

    /// The account's own PIN and two-step code are still asked for: the provider's word
    /// replaces the password and nothing else.
    pub(crate) fn sign_in_with_single_sign_on(
        &self,
        action_context: &ActionContext,
        user_id: UserId,
        device: DeviceRegistration,
        request_is_remote: bool,
        pin: Option<&str>,
        second_step: Option<String>,
    ) -> Result<ActionCommit<AuthenticatedActor>> {
        let stored_user = self.required_user(user_id)?;
        self.ensure_session_allowed(&stored_user, request_is_remote)?;
        let pin_revision = self.store.verify_profile_pin(user_id, pin)?;
        self.start_proven_session(
            action_context,
            stored_user,
            device,
            request_is_remote,
            Proof {
                method: "single_sign_on",
                pin_revision: Some(pin_revision),
                second_step: Some(second_step),
            },
        )
    }

    /// The provider's username, or the closest one nobody has yet. An existing account
    /// with that name belongs to somebody else as far as VOLT knows.
    fn free_username(&self, identity: &Identity) -> Result<String> {
        let mailbox = |address: &String| {
            address.split('@').next().map(str::to_string).filter(|name| !name.is_empty())
        };
        let wanted = identity
            .username
            .as_ref()
            .and_then(mailbox)
            .or_else(|| identity.email.as_ref().and_then(mailbox))
            .or_else(|| identity.name.clone())
            .unwrap_or_else(|| "viewer".to_string());
        for number in 1..=MAX_USERNAME_TRIES {
            let candidate = match number {
                1 => shortened(&wanted, MAX_USERNAME_CHARS),
                _ => {
                    let ending = format!("-{number}");
                    let start = shortened(&wanted, MAX_USERNAME_CHARS - ending.len());
                    format!("{start}{ending}")
                }
            };
            match self.available_username(&candidate) {
                Err(error)
                    if matches!(
                        error.downcast_ref::<AccountValidationError>(),
                        Some(AccountValidationError::UsernameTaken)
                    ) => {}
                result => return result,
            }
        }
        bail!("VOLT couldn’t find a free username for you. Ask the person who runs this server.")
    }
}

fn shortened(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect::<String>().trim().to_string()
}
