use std::net::IpAddr;
use std::str::FromStr;

use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use uuid::Uuid;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::Role;
use volt_model::identity::ids::{DeviceId, SessionId, UserId};

use crate::authz::model::ActorContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditCategory {
    Identity,
    Security,
    Authorization,
    Library,
    Operations,
}

impl AuditCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Security => "security",
            Self::Authorization => "authorization",
            Self::Library => "library",
            Self::Operations => "operations",
        }
    }
}

impl FromStr for AuditCategory {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "identity" => Ok(Self::Identity),
            "security" => Ok(Self::Security),
            "authorization" => Ok(Self::Authorization),
            "library" => Ok(Self::Library),
            "operations" => Ok(Self::Operations),
            other => Err(anyhow!("unknown audit category {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    Succeeded,
    Denied,
    Failed,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Denied => "denied",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for AuditOutcome {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "succeeded" => Ok(Self::Succeeded),
            "denied" => Ok(Self::Denied),
            "failed" => Ok(Self::Failed),
            other => Err(anyhow!("unknown audit outcome {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOrigin {
    Graphql,
    Http,
    Cli,
    System,
}

impl AuditOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Graphql => "graphql",
            Self::Http => "http",
            Self::Cli => "cli",
            Self::System => "system",
        }
    }
}

impl FromStr for AuditOrigin {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "graphql" => Ok(Self::Graphql),
            "http" => Ok(Self::Http),
            "cli" => Ok(Self::Cli),
            "system" => Ok(Self::System),
            other => Err(anyhow!("unknown audit origin {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionContext {
    pub correlation_id: Uuid,
    pub origin: AuditOrigin,
    pub request_is_remote: bool,
    /// Where the request came from, when it came over the network.
    pub client_address: Option<IpAddr>,
}

impl ActionContext {
    pub fn from_address(mut self, address: IpAddr) -> Self {
        self.client_address = Some(address);
        self
    }

    pub fn graphql(request_is_remote: bool) -> Self {
        Self {
            correlation_id: Uuid::now_v7(),
            origin: AuditOrigin::Graphql,
            request_is_remote,
            client_address: None,
        }
    }

    pub fn http(request_is_remote: bool) -> Self {
        Self {
            correlation_id: Uuid::now_v7(),
            origin: AuditOrigin::Http,
            request_is_remote,
            client_address: None,
        }
    }

    pub fn cli() -> Self {
        Self {
            correlation_id: Uuid::now_v7(),
            origin: AuditOrigin::Cli,
            request_is_remote: false,
            client_address: None,
        }
    }

    pub fn system() -> Self {
        Self {
            correlation_id: Uuid::now_v7(),
            origin: AuditOrigin::System,
            request_is_remote: false,
            client_address: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCommit<T> {
    pub value: T,
    pub primary_event: EventEnvelope,
    pub secondary_events: Vec<EventEnvelope>,
}

impl<T> ActionCommit<T> {
    pub fn new(value: T, primary_event: EventEnvelope) -> Self {
        Self {
            value,
            primary_event,
            secondary_events: Vec::new(),
        }
    }

    pub fn with_secondary_events(mut self, secondary_events: Vec<EventEnvelope>) -> Self {
        self.secondary_events = secondary_events;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditActorRef {
    pub user_id: Option<UserId>,
    pub session_id: Option<SessionId>,
    pub device_id: Option<DeviceId>,
    pub role: Role,
    pub is_system: bool,
    pub request_is_remote: bool,
}

impl AuditActorRef {
    pub fn from_actor(actor: &ActorContext) -> Self {
        Self {
            user_id: actor.user_id(),
            session_id: actor.session_id(),
            device_id: actor.device_id(),
            role: actor.role,
            is_system: actor.is_system,
            request_is_remote: actor.request_is_remote,
        }
    }

    pub fn cli_system() -> Self {
        Self {
            user_id: None,
            session_id: None,
            device_id: None,
            role: Role::Admin,
            is_system: true,
            request_is_remote: false,
        }
    }

    pub fn system(request_is_remote: bool) -> Self {
        Self {
            request_is_remote,
            ..Self::cli_system()
        }
    }

    pub fn anonymous(request_is_remote: bool) -> Self {
        Self {
            user_id: None,
            session_id: None,
            device_id: None,
            role: Role::Anonymous,
            is_system: false,
            request_is_remote,
        }
    }

    pub fn authenticated(
        user_id: UserId,
        session_id: Option<SessionId>,
        device_id: Option<DeviceId>,
        role: Role,
        request_is_remote: bool,
    ) -> Self {
        Self {
            user_id: Some(user_id),
            session_id,
            device_id,
            role,
            is_system: false,
            request_is_remote,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRef {
    pub kind: String,
    pub id: String,
}

pub type AuditResourceRef = AuditRef;
pub type AuditTargetRef = AuditRef;

#[derive(Debug, Clone, PartialEq)]
pub struct AuditInsertRow {
    pub category: AuditCategory,
    pub action: String,
    pub outcome: AuditOutcome,
    pub origin: AuditOrigin,
    pub actor: AuditActorRef,
    pub resource: Option<AuditResourceRef>,
    pub target: Option<AuditTargetRef>,
    pub summary_json: Value,
}

impl AuditInsertRow {
    pub fn validate(&self) -> Result<()> {
        if !self.summary_json.is_object() {
            bail!("audit summary_json must be a JSON object");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub event_sequence: u64,
    pub event_id: Uuid,
    pub event_topic: String,
    pub occurred_at_ms: u64,
    pub correlation_id: Uuid,
    pub category: AuditCategory,
    pub action: String,
    pub outcome: AuditOutcome,
    pub origin: AuditOrigin,
    pub actor: AuditActorRef,
    pub resource: Option<AuditResourceRef>,
    pub target: Option<AuditTargetRef>,
    pub summary_json: Value,
}

/// What an entry is about, in the terms a server owner would use. Every entry has exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    SignIns,
    People,
    Libraries,
    Watching,
    Server,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditLogFilter {
    pub occurred_after_ms: Option<u64>,
    pub occurred_before_ms: Option<u64>,
    pub category: Option<AuditCategory>,
    pub outcome: Option<AuditOutcome>,
    pub origin: Option<AuditOrigin>,
    pub actor_user_id: Option<UserId>,
    /// Entries done by this person, done to them, or failed sign-ins with their username.
    pub involves_user_id: Option<UserId>,
    pub kind: Option<ActivityKind>,
    /// Leaves out session renewals, progress reports and other work nobody chose to do.
    pub hide_routine: bool,
    pub resource_kind: Option<String>,
    pub resource_id: Option<String>,
    pub correlation_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditLogPage {
    pub limit: u32,
    pub offset: u32,
}

pub const DEFAULT_AUDIT_LOG_LIMIT: u32 = 50;
pub const MAX_AUDIT_LOG_LIMIT: u32 = 500;

impl AuditLogPage {
    pub fn new(limit: u32, offset: u32) -> Result<Self> {
        let page = Self { limit, offset };
        page.validate()?;
        Ok(page)
    }

    pub fn validate(&self) -> Result<()> {
        if self.limit == 0 {
            bail!("limit must be positive");
        }
        if self.limit > MAX_AUDIT_LOG_LIMIT {
            bail!("limit must not exceed {MAX_AUDIT_LOG_LIMIT}");
        }
        Ok(())
    }
}

impl Default for AuditLogPage {
    fn default() -> Self {
        Self {
            limit: DEFAULT_AUDIT_LOG_LIMIT,
            offset: 0,
        }
    }
}
