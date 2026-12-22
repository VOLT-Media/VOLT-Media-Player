//! Storage and rules for invitation and password reset links.
//!
//! The secret carries 256 bits of entropy, so only its SHA-256 digest is stored.
//! A link stops working when it expires, is used up, or when the administrator who
//! made it is removed, turned off or loses the right to manage users.

use anyhow::{Result, anyhow};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use volt_model::identity::access::{LibraryAction, ScopedResourceKind};
use volt_model::identity::ids::LibraryId;

use super::*;
use crate::identity::links::{
    ACCOUNT_LINK_DELETED_TOPIC, AcceptInviteCommand, AccountLink, AccountLinkError,
    AccountLinkKind, AccountLinkPreview, CreatedAccountLink, INVITE_CREATED_TOPIC, InviteLibraries,
    PASSWORD_RESET_LINK_CREATED_TOPIC,
};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx};

/// Unused links are kept for this long after they expire, so an administrator can
/// still see that one lapsed.
const EXPIRED_LINK_RETENTION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// Selects a link that can still be used, by the digest of its secret.
const USABLE_LINK_SQL: &str = "
    SELECT l.link_id, l.kind, l.user_id, l.all_libraries, l.expires_at_ms,
           creator.display_name AS created_by, target.username AS username
      FROM account_links l
      LEFT JOIN users creator ON creator.user_id = l.created_by_user_id
      LEFT JOIN users target ON target.user_id = l.user_id
     WHERE l.token_hash = {}
       AND l.expires_at_ms > {}
       AND l.used_count < l.max_uses
       AND (l.user_id IS NULL OR target.disabled = {})
       AND (l.created_by_user_id IS NULL OR (
            creator.disabled = {}
            AND (creator.role = 'admin' OR EXISTS (
                SELECT 1 FROM global_entitlements g
                 WHERE g.user_id = creator.user_id AND g.entitlement = 'users_manage'))))
";

struct UsableLink {
    id: String,
    kind: AccountLinkKind,
    user_id: Option<UserId>,
    all_libraries: bool,
    preview: AccountLinkPreview,
}

pub(crate) struct NewAccountLink {
    pub kind: AccountLinkKind,
    pub label: Option<String>,
    pub user_id: Option<UserId>,
    pub libraries: InviteLibraries,
    pub max_uses: u32,
    pub lifetime_hours: u32,
}

impl IdentityService {
    pub(crate) fn create_account_link(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        new: NewAccountLink,
    ) -> Result<ActionCommit<CreatedAccountLink>> {
        let now = TimestampMs::now();
        let token = generate_link_token();
        let token_hash = link_token_hash(&token);
        let link = AccountLink {
            id: Uuid::now_v7(),
            kind: new.kind,
            label: new.label,
            user_id: new.user_id,
            libraries: new.libraries,
            max_uses: new.max_uses,
            used_count: 0,
            created_at: now,
            expires_at: TimestampMs(now.0 + u64::from(new.lifetime_hours) * 60 * 60 * 1000),
        };
        let created_by = audit_actor.user_id;
        let action_context = action_context.clone();
        let tx_link = link.clone();
        let event = self.store.with_transaction(move |tx| {
            let link = tx_link.clone();
            let token_hash = token_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                tx.execute(
                    "DELETE FROM account_links WHERE expires_at_ms < {}",
                    &[SqlArg::I64(
                        now.0.saturating_sub(EXPIRED_LINK_RETENTION_MS).try_into()?,
                    )],
                )
                .await?;
                if let Some(user_id) = link.user_id {
                    // Only the newest reset link for an account works.
                    tx.execute(
                        "DELETE FROM account_links WHERE user_id = {}",
                        &[SqlArg::Text(user_id.to_string())],
                    )
                    .await?;
                }
                insert_link(tx, &link, &token_hash, created_by).await?;
                let topic = match link.kind {
                    AccountLinkKind::Invite => INVITE_CREATED_TOPIC,
                    AccountLinkKind::PasswordReset => PASSWORD_RESET_LINK_CREATED_TOPIC,
                };
                let summary = json!({
                    "link_id": link.id.to_string(),
                    "expires_at_ms": link.expires_at.0,
                    "max_uses": link.max_uses,
                });
                let event = insert_event_log_row_tx(
                    tx,
                    topic.to_string(),
                    Some(action_context.correlation_id),
                    summary.clone(),
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: format!("create_{}_link", link.kind.as_str()),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(link_resource(&link)),
                        target: None,
                        summary_json: summary,
                    },
                )
                .await?;
                Ok(event)
            })
        })?;
        Ok(ActionCommit::new(CreatedAccountLink { link, token }, event))
    }

    /// Every link that has not been cleaned up yet, newest first.
    pub(crate) fn account_links(&self) -> Result<Vec<AccountLink>> {
        let datastore = self.store.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT link_id, kind, label, user_id, all_libraries, max_uses, used_count,
                        created_at_ms, expires_at_ms
                   FROM account_links ORDER BY created_at_ms DESC, link_id DESC",
                &[],
            )
            .await?;
            let library_rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT link_id, library_id FROM account_link_libraries ORDER BY library_id",
                &[],
            )
            .await?;
            let mut libraries: HashMap<String, Vec<LibraryId>> = HashMap::new();
            for row in &library_rows {
                libraries
                    .entry(row.text("link_id")?)
                    .or_default()
                    .push(parse_library_id(&row.text("library_id")?)?);
            }
            rows.iter()
                .map(|row| {
                    let id = row.text("link_id")?;
                    let selected = libraries.remove(&id).unwrap_or_default();
                    row_to_link(row, &id, selected)
                })
                .collect()
        })
    }

    pub(crate) fn delete_account_link(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        link_id: Uuid,
    ) -> Result<Option<ActionCommit<()>>> {
        let action_context = action_context.clone();
        self.store.with_transaction(move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                let deleted = tx
                    .execute(
                        "DELETE FROM account_links WHERE link_id = {}",
                        &[SqlArg::Text(link_id.to_string())],
                    )
                    .await?;
                if deleted == 0 {
                    return Ok(None);
                }
                let summary = json!({ "link_id": link_id.to_string() });
                let event = insert_event_log_row_tx(
                    tx,
                    ACCOUNT_LINK_DELETED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    summary.clone(),
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "delete_account_link".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "account_link".to_string(),
                            id: link_id.to_string(),
                        }),
                        target: None,
                        summary_json: summary,
                    },
                )
                .await?;
                Ok(Some(ActionCommit::new((), event)))
            })
        })
    }

    /// The link behind `token`, or `None` once it can no longer be used.
    pub(crate) fn account_link_preview(&self, token: &str) -> Result<Option<AccountLinkPreview>> {
        let token_hash = link_token_hash(token);
        let datastore = self.store.datastore();
        wait_for_sql(async move {
            Ok(usable_link(datastore.read_exec(), &token_hash)
                .await?
                .map(|link| link.preview))
        })
    }

    /// Checks an invitation's account details before anything is written.
    pub(crate) fn validate_invited_account(&self, command: &AcceptInviteCommand) -> Result<()> {
        if command.password.chars().count() < MIN_SELF_SERVICE_PASSWORD_CHARS {
            return Err(AccountValidationError::PasswordTooShort.into());
        }
        self.available_username(&command.username).map(|_| ())
    }

    /// Creates the invited account with its libraries, and counts one use of the
    /// link, in a single transaction.
    pub(crate) fn accept_invite(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        command: AcceptInviteCommand,
    ) -> Result<ActionCommit<UserProfile>> {
        self.validate_invited_account(&command)?;
        let username = self.available_username(&command.username)?;
        let display_name = match command.display_name.trim() {
            "" => username.clone(),
            display_name => display_name.to_string(),
        };
        let user = UserProfile {
            id: UserId::new(),
            username,
            display_name,
            role: Role::User,
            disabled: false,
        };
        let password_hash = hash_secret(&normalize_non_empty(&command.password, "password")?)?;
        let token_hash = link_token_hash(&command.token);
        let store = self.store.clone();
        let action_context = action_context.clone();
        let commit = self.store.with_transaction(move |tx| {
            let store = store.clone();
            let user = user.clone();
            let password_hash = password_hash.clone();
            let token_hash = token_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                let link = usable_link(SqlExec::Tx(tx), &token_hash)
                    .await?
                    .filter(|link| link.kind == AccountLinkKind::Invite)
                    .ok_or(AccountLinkError::Unavailable)?;
                // Two people may open the last use at once; only one update matches.
                let claimed = tx
                    .execute(
                        "UPDATE account_links SET used_count = used_count + 1
                          WHERE link_id = {} AND used_count < max_uses",
                        &[SqlArg::Text(link.id.clone())],
                    )
                    .await?;
                if claimed != 1 {
                    return Err(AccountLinkError::Unavailable.into());
                }
                store
                    .create_user_in(tx, &user, &password_hash, &UserPolicy::default())
                    .await?;
                let libraries = link_libraries(tx, &link).await?;
                for library_id in &libraries {
                    for action in [
                        LibraryAction::Browse,
                        LibraryAction::Play,
                        LibraryAction::Download,
                    ] {
                        store
                            .grant_scoped_entitlement_in(
                                tx,
                                &GrantScopedEntitlementCommand {
                                    user_id: user.id,
                                    resource_kind: ScopedResourceKind::Library,
                                    resource_id: library_id.clone(),
                                    entitlement: ScopedEntitlement::Library(action),
                                },
                            )
                            .await?;
                    }
                }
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
                        action: "accept_invite".to_string(),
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
                            "link_id": link.id,
                            "library_count": libraries.len(),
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

    /// Sets a new password through a reset link and ends every session the account
    /// had. Changing the password removes the link, so it works once.
    pub(crate) fn reset_password_with_link(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        token: &str,
        new_password: &str,
    ) -> Result<ActionCommit<UserProfile>> {
        let new_password = normalize_non_empty(new_password, "new password")?;
        if new_password.chars().count() < MIN_SELF_SERVICE_PASSWORD_CHARS {
            return Err(AccountValidationError::PasswordTooShort.into());
        }
        let token_hash = link_token_hash(token);
        let user_id = self.reset_link_user(&token_hash)?;
        let user = self.required_user(user_id)?.user;
        let password_hash = hash_secret(&new_password)?;
        let store = self.store.clone();
        let action_context = action_context.clone();
        let commit = self.store.with_transaction(move |tx| {
            let store = store.clone();
            let user = user.clone();
            let password_hash = password_hash.clone();
            let token_hash = token_hash.clone();
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            Box::pin(async move {
                // The account may have become the owner after the link was made.
                super::super::persistence::protect_owner(tx, user_id).await?;
                usable_link(SqlExec::Tx(tx), &token_hash)
                    .await?
                    .filter(|link| link.user_id == Some(user_id))
                    .ok_or(AccountLinkError::Unavailable)?;
                store
                    .update_password_in(tx, user_id, &password_hash)
                    .await?;
                let revoked_session_count =
                    store.revoke_sessions_for_user_in(tx, user_id, None).await?;
                let event = insert_event_log_row_tx(
                    tx,
                    PASSWORD_CHANGED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(PasswordChanged { user_id })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Security,
                        action: "reset_password_with_link".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "user".to_string(),
                            id: user_id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({ "revoked_session_count": revoked_session_count }),
                    },
                )
                .await?;
                let sessions_revoked = insert_event_log_row_tx(
                    tx,
                    USER_SESSIONS_REVOKED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(UserSessionsRevoked {
                        user_id,
                        revoked_session_count,
                        except_session_id: None,
                    })?,
                )
                .await?;
                Ok(ActionCommit::new(user, event).with_secondary_events(vec![sessions_revoked]))
            })
        })?;
        self.invalidate_cached_password_credential(user_id)?;
        self.refresh_cached_password_credential(user_id)?;
        Ok(commit)
    }

    fn reset_link_user(&self, token_hash: &str) -> Result<UserId> {
        let datastore = self.store.datastore();
        let token_hash = token_hash.to_string();
        wait_for_sql(async move {
            usable_link(datastore.read_exec(), &token_hash)
                .await?
                .and_then(|link| link.user_id)
                .ok_or_else(|| AccountLinkError::Unavailable.into())
        })
    }
}

async fn usable_link(exec: SqlExec<'_, '_>, token_hash: &str) -> Result<Option<UsableLink>> {
    let row = SqlRuntime::fetch_optional(
        exec,
        USABLE_LINK_SQL,
        &[
            SqlArg::Text(token_hash.to_string()),
            SqlArg::I64(TimestampMs::now().0.try_into()?),
            SqlArg::Bool(false),
            SqlArg::Bool(false),
        ],
    )
    .await?;
    row.map(|row| {
        let kind = parse_link_kind(&row.text("kind")?)?;
        Ok(UsableLink {
            id: row.text("link_id")?,
            kind,
            user_id: row.opt_text("user_id")?.map(|id| id.parse()).transpose()?,
            all_libraries: row.i64("all_libraries")? != 0,
            preview: AccountLinkPreview {
                kind,
                created_by: row.opt_text("created_by")?,
                username: row.opt_text("username")?,
                expires_at: TimestampMs(row.i64("expires_at_ms")?.try_into()?),
            },
        })
    })
    .transpose()
}

async fn link_libraries(tx: &mut SqlTx<'_>, link: &UsableLink) -> Result<Vec<String>> {
    let rows = if link.all_libraries {
        SqlRuntime::fetch_all(
            SqlExec::Tx(tx),
            "SELECT library_root_id AS library_id FROM library_roots",
            &[],
        )
        .await?
    } else {
        SqlRuntime::fetch_all(
            SqlExec::Tx(tx),
            "SELECT library_id FROM account_link_libraries WHERE link_id = {}",
            &[SqlArg::Text(link.id.clone())],
        )
        .await?
    };
    rows.iter().map(|row| row.text("library_id")).collect()
}

async fn insert_link(
    tx: &mut SqlTx<'_>,
    link: &AccountLink,
    token_hash: &str,
    created_by: Option<UserId>,
) -> Result<()> {
    let selected = match &link.libraries {
        InviteLibraries::All => None,
        InviteLibraries::Selected(ids) => Some(ids),
    };
    tx.execute(
        "INSERT INTO account_links (
            link_id, kind, token_hash, label, created_by_user_id, user_id,
            all_libraries, max_uses, used_count, created_at_ms, expires_at_ms
         ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, 0, {}, {})",
        &[
            SqlArg::Text(link.id.to_string()),
            SqlArg::Text(link.kind.as_str().to_string()),
            SqlArg::Text(token_hash.to_string()),
            SqlArg::OptText(link.label.clone()),
            SqlArg::OptText(created_by.map(|id| id.to_string())),
            SqlArg::OptText(link.user_id.map(|id| id.to_string())),
            SqlArg::I64(i64::from(selected.is_none())),
            SqlArg::I64(i64::from(link.max_uses)),
            SqlArg::I64(link.created_at.0.try_into()?),
            SqlArg::I64(link.expires_at.0.try_into()?),
        ],
    )
    .await?;
    for library_id in selected.into_iter().flatten() {
        tx.execute(
            "INSERT INTO account_link_libraries (link_id, library_id) VALUES ({}, {})
             ON CONFLICT (link_id, library_id) DO NOTHING",
            &[
                SqlArg::Text(link.id.to_string()),
                SqlArg::Text(library_id.to_string()),
            ],
        )
        .await?;
    }
    Ok(())
}

fn row_to_link(row: &SqlRow, id: &str, selected: Vec<LibraryId>) -> Result<AccountLink> {
    Ok(AccountLink {
        id: Uuid::parse_str(id)?,
        kind: parse_link_kind(&row.text("kind")?)?,
        label: row.opt_text("label")?,
        user_id: row.opt_text("user_id")?.map(|id| id.parse()).transpose()?,
        libraries: if row.i64("all_libraries")? != 0 {
            InviteLibraries::All
        } else {
            InviteLibraries::Selected(selected)
        },
        max_uses: row.i64("max_uses")?.try_into()?,
        used_count: row.i64("used_count")?.try_into()?,
        created_at: TimestampMs(row.i64("created_at_ms")?.try_into()?),
        expires_at: TimestampMs(row.i64("expires_at_ms")?.try_into()?),
    })
}

fn link_resource(link: &AccountLink) -> AuditResourceRef {
    match link.user_id {
        Some(user_id) => AuditResourceRef {
            kind: "user".to_string(),
            id: user_id.to_string(),
        },
        None => AuditResourceRef {
            kind: "account_link".to_string(),
            id: link.id.to_string(),
        },
    }
}

fn parse_link_kind(value: &str) -> Result<AccountLinkKind> {
    match value {
        "invite" => Ok(AccountLinkKind::Invite),
        "password_reset" => Ok(AccountLinkKind::PasswordReset),
        other => Err(anyhow!("unknown account link kind '{other}'")),
    }
}

fn parse_library_id(value: &str) -> Result<LibraryId> {
    value
        .parse()
        .map_err(|error| anyhow!("invalid library id '{value}': {error}"))
}

fn generate_link_token() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn link_token_hash(token: &str) -> String {
    Sha256::digest(token.trim().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
