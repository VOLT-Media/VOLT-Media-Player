//! Which libraries an account may watch: every library, or a chosen set.
//!
//! "Every library" is the `library_watch_all` global entitlement, so libraries
//! added later are included. A chosen set is stored as per-library entitlements.

use std::collections::BTreeSet;

use anyhow::Result;
use volt_model::identity::access::{GlobalEntitlement, LibraryAction};
use volt_model::identity::events::{USER_POLICY_UPDATED_TOPIC, UserPolicyUpdated};
use volt_model::identity::ids::{LibraryId, UserId};

use super::IdentityService;
use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime};

/// The actions that watching a library needs. Management grants are separate and
/// survive a change of watch access.
const WATCH_ACTIONS: [&str; 3] = ["browse", "play", "download"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserLibraryAccess {
    All,
    Selected(BTreeSet<String>),
}

impl UserLibraryAccess {
    pub fn selected(ids: impl IntoIterator<Item = LibraryId>) -> Self {
        Self::Selected(ids.into_iter().map(|id| id.to_string()).collect())
    }

    pub fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    pub fn library_ids(&self) -> Vec<String> {
        match self {
            Self::All => Vec::new(),
            Self::Selected(ids) => ids.iter().cloned().collect(),
        }
    }
}

impl IdentityService {
    pub fn library_access(&self, user_id: UserId) -> Result<UserLibraryAccess> {
        let global = self.store.list_global_entitlements(user_id)?;
        if global.contains(&GlobalEntitlement::LibraryWatchAll)
            || global.contains(&GlobalEntitlement::LibraryAdmin)
        {
            return Ok(UserLibraryAccess::All);
        }
        let (libraries, _, _) = self.store.list_scoped_entitlements(user_id)?;
        Ok(UserLibraryAccess::selected(
            libraries
                .into_iter()
                .filter(|(_, actions)| {
                    actions.contains(&LibraryAction::Browse)
                        && actions.contains(&LibraryAction::Play)
                })
                .map(|(id, _)| id),
        ))
    }

    pub fn set_library_access_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        access: UserLibraryAccess,
    ) -> Result<ActionCommit<UserLibraryAccess>> {
        let policy = self.required_user(user_id)?.policy;
        let action_context = action_context.clone();
        self.store.with_transaction(move |transaction| {
            let access = access.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let policy = policy.clone();
            Box::pin(async move {
                let user = user_id.to_string();
                let watch_all = GlobalEntitlement::LibraryWatchAll.as_str().to_string();
                SqlRuntime::execute(
                    SqlExec::Tx(transaction),
                    "DELETE FROM global_entitlements WHERE user_id = {} AND entitlement = {}",
                    &[SqlArg::Text(user.clone()), SqlArg::Text(watch_all.clone())],
                )
                .await?;
                SqlRuntime::execute(
                    SqlExec::Tx(transaction),
                    "DELETE FROM scoped_entitlements
                      WHERE user_id = {} AND resource_kind = 'library'
                        AND entitlement IN ('browse', 'play', 'download')",
                    &[SqlArg::Text(user.clone())],
                )
                .await?;
                match &access {
                    UserLibraryAccess::All => {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "INSERT INTO global_entitlements (user_id, entitlement) VALUES ({}, {})",
                            &[SqlArg::Text(user.clone()), SqlArg::Text(watch_all)],
                        )
                        .await?;
                    }
                    UserLibraryAccess::Selected(ids) => {
                        for id in ids {
                            for action in WATCH_ACTIONS {
                                SqlRuntime::execute(
                                    SqlExec::Tx(transaction),
                                    "INSERT INTO scoped_entitlements
                                        (user_id, resource_kind, resource_id, entitlement)
                                     VALUES ({}, 'library', {}, {})",
                                    &[
                                        SqlArg::Text(user.clone()),
                                        SqlArg::Text(id.clone()),
                                        SqlArg::Text(action.to_string()),
                                    ],
                                )
                                .await?;
                            }
                        }
                    }
                }
                // Clients already refresh an account's access on this topic.
                let event = insert_event_log_row_tx(
                    transaction,
                    USER_POLICY_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserPolicyUpdated { user_id, policy })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_user_library_access".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user,
                        }),
                        target: None,
                        summary_json: serde_json::json!({
                            "all_libraries": access.is_all(),
                            "library_ids": access.library_ids(),
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(access, event))
            })
        })
    }
}
