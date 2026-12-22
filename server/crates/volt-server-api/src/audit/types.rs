use std::collections::HashMap;

use async_graphql::{Enum, InputObject, Json, SimpleObject};
use volt_server_core::audit::model::{
    ActivityKind, AuditCategory, AuditEntry, AuditLogFilter, AuditLogPage, AuditOrigin,
    AuditOutcome, DEFAULT_AUDIT_LOG_LIMIT, MAX_AUDIT_LOG_LIMIT,
};

use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AuditCategoryType {
    Identity,
    Security,
    Authorization,
    Library,
    Operations,
}

/// What an entry is about, as shown in the activity log's type filter.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum ActivityKindType {
    SignIns,
    People,
    Libraries,
    Watching,
    Server,
}

impl From<ActivityKindType> for ActivityKind {
    fn from(value: ActivityKindType) -> Self {
        match value {
            ActivityKindType::SignIns => Self::SignIns,
            ActivityKindType::People => Self::People,
            ActivityKindType::Libraries => Self::Libraries,
            ActivityKindType::Watching => Self::Watching,
            ActivityKindType::Server => Self::Server,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AuditOutcomeType {
    Succeeded,
    Denied,
    Failed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum AuditOriginType {
    Graphql,
    Http,
    Cli,
    System,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditActorType {
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub device_id: Option<String>,
    pub role: super::super::identity::types::RoleType,
    pub is_system: bool,
    pub request_is_remote: bool,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditRefType {
    pub kind: String,
    pub id: String,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditEntryType {
    pub event_sequence: Long,
    pub event_id: String,
    pub event_topic: String,
    pub occurred_at_ms: Long,
    pub correlation_id: String,
    pub category: AuditCategoryType,
    pub action: String,
    pub outcome: AuditOutcomeType,
    pub origin: AuditOriginType,
    pub actor: AuditActorType,
    pub resource: Option<AuditRefType>,
    pub target: Option<AuditRefType>,
    pub summary_json: Json<serde_json::Value>,
    /// The person who did it, by display name. Kept for people who have since been removed.
    pub actor_name: Option<String>,
    pub device_name: Option<String>,
    /// The person, library, title or device it was done to. Missing when that is gone.
    pub resource_name: Option<String>,
    pub target_name: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditLogConnectionType {
    pub nodes: Vec<AuditEntryType>,
    pub total_count: u64,
}

#[derive(Debug, Clone, InputObject)]
pub struct ConnectionPageInput {
    pub limit: Option<i32>,
    pub offset: Option<i32>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditLogFilterInput {
    pub occurred_after_ms: Option<Long>,
    pub occurred_before_ms: Option<Long>,
    pub category: Option<AuditCategoryType>,
    pub outcome: Option<AuditOutcomeType>,
    pub origin: Option<AuditOriginType>,
    pub actor_user_id: Option<String>,
    /// Entries done by this person or to them, including failed sign-ins with their username.
    pub involves_user_id: Option<String>,
    pub kind: Option<ActivityKindType>,
    /// Leave out session renewals, progress reports and other automatic work.
    pub hide_routine: Option<bool>,
    pub resource_kind: Option<String>,
    pub resource_id: Option<String>,
    pub correlation_id: Option<String>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AuditLogHistoryInput {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<AuditLogFilterInput>,
}

impl From<AuditCategoryType> for AuditCategory {
    fn from(value: AuditCategoryType) -> Self {
        match value {
            AuditCategoryType::Identity => Self::Identity,
            AuditCategoryType::Security => Self::Security,
            AuditCategoryType::Authorization => Self::Authorization,
            AuditCategoryType::Library => Self::Library,
            AuditCategoryType::Operations => Self::Operations,
        }
    }
}

impl From<AuditOutcomeType> for AuditOutcome {
    fn from(value: AuditOutcomeType) -> Self {
        match value {
            AuditOutcomeType::Succeeded => Self::Succeeded,
            AuditOutcomeType::Denied => Self::Denied,
            AuditOutcomeType::Failed => Self::Failed,
        }
    }
}

impl From<AuditOriginType> for AuditOrigin {
    fn from(value: AuditOriginType) -> Self {
        match value {
            AuditOriginType::Graphql => Self::Graphql,
            AuditOriginType::Http => Self::Http,
            AuditOriginType::Cli => Self::Cli,
            AuditOriginType::System => Self::System,
        }
    }
}

impl TryFrom<AuditLogFilterInput> for AuditLogFilter {
    type Error = async_graphql::Error;

    fn try_from(value: AuditLogFilterInput) -> Result<Self, Self::Error> {
        Ok(Self {
            occurred_after_ms: value.occurred_after_ms.map(|value| value.0),
            occurred_before_ms: value.occurred_before_ms.map(|value| value.0),
            category: value.category.map(Into::into),
            outcome: value.outcome.map(Into::into),
            origin: value.origin.map(Into::into),
            actor_user_id: value
                .actor_user_id
                .map(|value| value.parse::<volt_model::identity::ids::UserId>())
                .transpose()
                .map_err(|error| async_graphql::Error::new(error.to_string()))?,
            involves_user_id: value
                .involves_user_id
                .map(|value| value.parse::<volt_model::identity::ids::UserId>())
                .transpose()
                .map_err(|error| async_graphql::Error::new(error.to_string()))?,
            kind: value.kind.map(Into::into),
            hide_routine: value.hide_routine.unwrap_or_default(),
            resource_kind: value.resource_kind,
            resource_id: value.resource_id,
            correlation_id: value
                .correlation_id
                .map(|value| uuid::Uuid::parse_str(&value))
                .transpose()
                .map_err(|error| async_graphql::Error::new(error.to_string()))?,
        })
    }
}

pub fn parse_page_input(
    value: Option<ConnectionPageInput>,
) -> Result<AuditLogPage, async_graphql::Error> {
    let default = AuditLogPage::default();
    match value {
        None => Ok(default),
        Some(value) => {
            let limit = value.limit.unwrap_or(default.limit as i32);
            let offset = value.offset.unwrap_or(default.offset as i32);
            if limit <= 0 {
                return Err(async_graphql::Error::new("limit must be positive"));
            }
            if offset < 0 {
                return Err(async_graphql::Error::new("offset must be non-negative"));
            }
            AuditLogPage::new(limit as u32, offset as u32)
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        }
    }
}

pub fn parse_history_input(
    value: Option<AuditLogHistoryInput>,
) -> Result<(u64, u32, AuditLogFilter), async_graphql::Error> {
    let value = value.unwrap_or(AuditLogHistoryInput {
        after_sequence: None,
        limit: None,
        filter: None,
    });
    let limit = value.limit.unwrap_or(DEFAULT_AUDIT_LOG_LIMIT as i32);
    if limit <= 0 {
        return Err(async_graphql::Error::new("limit must be positive"));
    }
    let limit =
        u32::try_from(limit).map_err(|_| async_graphql::Error::new("limit is too large"))?;
    if limit > MAX_AUDIT_LOG_LIMIT {
        return Err(async_graphql::Error::new(format!(
            "limit must not exceed {MAX_AUDIT_LOG_LIMIT}"
        )));
    }
    let filter = value
        .filter
        .map(TryInto::try_into)
        .transpose()?
        .unwrap_or_default();
    Ok((value.after_sequence.unwrap_or_default().0, limit, filter))
}

impl AuditEntryType {
    pub fn new(value: AuditEntry, names: &HashMap<String, String>) -> Self {
        let name = |id: Option<String>| id.and_then(|id| names.get(&id).cloned());
        let item_id = value
            .summary_json
            .get("item_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        Self {
            actor_name: name(value.actor.user_id.map(|id| id.to_string())),
            device_name: name(value.actor.device_id.map(|id| id.to_string())),
            resource_name: name(value.resource.as_ref().map(|resource| resource.id.clone()))
                .or_else(|| name(item_id)),
            target_name: name(value.target.as_ref().map(|target| target.id.clone())),
            event_sequence: Long(value.event_sequence),
            event_id: value.event_id.to_string(),
            event_topic: value.event_topic,
            occurred_at_ms: Long(value.occurred_at_ms),
            correlation_id: value.correlation_id.to_string(),
            category: match value.category {
                AuditCategory::Identity => AuditCategoryType::Identity,
                AuditCategory::Security => AuditCategoryType::Security,
                AuditCategory::Authorization => AuditCategoryType::Authorization,
                AuditCategory::Library => AuditCategoryType::Library,
                AuditCategory::Operations => AuditCategoryType::Operations,
            },
            action: value.action,
            outcome: match value.outcome {
                AuditOutcome::Succeeded => AuditOutcomeType::Succeeded,
                AuditOutcome::Denied => AuditOutcomeType::Denied,
                AuditOutcome::Failed => AuditOutcomeType::Failed,
            },
            origin: match value.origin {
                AuditOrigin::Graphql => AuditOriginType::Graphql,
                AuditOrigin::Http => AuditOriginType::Http,
                AuditOrigin::Cli => AuditOriginType::Cli,
                AuditOrigin::System => AuditOriginType::System,
            },
            actor: AuditActorType {
                user_id: value.actor.user_id.map(|id| id.to_string()),
                session_id: value.actor.session_id.map(|id| id.to_string()),
                device_id: value.actor.device_id.map(|id| id.to_string()),
                role: value.actor.role.into(),
                is_system: value.actor.is_system,
                request_is_remote: value.actor.request_is_remote,
            },
            resource: value.resource.map(|resource| AuditRefType {
                kind: resource.kind,
                id: resource.id,
            }),
            target: value.target.map(|target| AuditRefType {
                kind: target.kind,
                id: target.id,
            }),
            summary_json: Json(value.summary_json),
        }
    }
}
