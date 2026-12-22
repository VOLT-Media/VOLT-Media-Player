use serde::{Deserialize, Serialize};

use super::address::PublicHost;

/// 443 is where browsers look, and where certificate authorities validate.
pub const PUBLIC_HTTPS_PORT: u16 = 443;
/// An unprivileged port next to VOLT's usual 7070.
pub const DEFAULT_HTTPS_PORT: u16 = 7443;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAccessMode {
    #[default]
    Off,
    /// Devices join Tailscale or another private network, which already encrypts
    /// everything between them.
    PrivateNetwork,
    /// VOLT obtains and renews a free certificate.
    Automatic,
    /// The owner keeps certificate files on this computer.
    OwnCertificate,
    /// Another program provides HTTPS and passes requests on.
    Proxy,
}

/// What the owner asks for on the setup page.
#[derive(Debug, Clone, Default)]
pub struct RemoteAccessRequest {
    pub mode: RemoteAccessMode,
    /// Empty means "use my internet address" in automatic mode and "find Tailscale" on
    /// a private network.
    pub address: Option<String>,
    pub local_port: Option<u16>,
    pub public_port: Option<u16>,
    pub open_router_port: bool,
    pub certificate_path: Option<String>,
    pub key_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteAccessSettings {
    pub mode: RemoteAccessMode,
    pub host: Option<PublicHost>,
    /// The private-network address the owner typed, or `None` to look for Tailscale.
    pub private_address: Option<String>,
    /// The host is this home's internet address and follows it when it changes.
    pub follow_internet_address: bool,
    pub local_port: u16,
    pub public_port: u16,
    pub open_router_port: bool,
    pub certificate_path: Option<String>,
    pub key_path: Option<String>,
}

impl Default for RemoteAccessSettings {
    fn default() -> Self {
        Self {
            mode: RemoteAccessMode::Off,
            host: None,
            private_address: None,
            follow_internet_address: false,
            local_port: DEFAULT_HTTPS_PORT,
            public_port: PUBLIC_HTTPS_PORT,
            open_router_port: true,
            certificate_path: None,
            key_path: None,
        }
    }
}

impl RemoteAccessSettings {
    pub fn serves_https(&self) -> bool {
        matches!(
            self.mode,
            RemoteAccessMode::Automatic | RemoteAccessMode::OwnCertificate
        )
    }

    pub fn url(&self) -> Option<String> {
        self.host
            .as_ref()
            .filter(|_| self.serves_https() || self.mode == RemoteAccessMode::Proxy)
            .map(|host| host.https_url(self.public_port))
    }
}

/// The innermost cause, which is the part that says what happened.
pub(super) fn root_cause(error: &(dyn std::error::Error + 'static)) -> String {
    let mut cause = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}

/// What went wrong and what to do about it, in the owner's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Advice {
    pub problem: String,
    pub fix: String,
    pub technical: Option<String>,
}

impl Advice {
    pub fn new(problem: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            problem: problem.into(),
            fix: fix.into(),
            technical: None,
        }
    }

    pub fn with_technical(mut self, detail: impl Into<String>) -> Self {
        self.technical = Some(detail.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    /// Worth knowing, or impossible to tell from inside the home.
    Unsure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessCheck {
    pub id: &'static str,
    pub status: CheckStatus,
    pub title: String,
    pub detail: String,
    pub fix: Option<String>,
    pub technical: Option<String>,
}

impl RemoteAccessCheck {
    pub fn passed(id: &'static str, title: &str, detail: impl Into<String>) -> Self {
        Self {
            id,
            status: CheckStatus::Passed,
            title: title.into(),
            detail: detail.into(),
            fix: None,
            technical: None,
        }
    }

    pub fn failed(id: &'static str, title: &str, advice: Advice) -> Self {
        Self {
            id,
            status: CheckStatus::Failed,
            title: title.into(),
            detail: advice.problem,
            fix: Some(advice.fix),
            technical: advice.technical,
        }
    }

    pub fn unsure(id: &'static str, title: &str, advice: Advice) -> Self {
        Self {
            status: CheckStatus::Unsure,
            ..Self::failed(id, title, advice)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAccessState {
    Off,
    /// Setting up or testing right now.
    Working,
    Ready,
    /// Set up, but nothing has confirmed that it works from outside.
    Untested,
    NeedsAttention,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessStatus {
    pub state: RemoteAccessState,
    pub mode: RemoteAccessMode,
    /// What to type into the apps when away from home.
    pub url: Option<String>,
    /// The step VOLT is on while `state` is `working`.
    pub activity: Option<String>,
    pub address: Option<String>,
    pub follows_internet_address: bool,
    pub internet_address: Option<String>,
    pub local_address: Option<String>,
    pub local_port: u16,
    pub public_port: u16,
    pub open_router_port: bool,
    pub router_port_open: bool,
    pub certificate_path: Option<String>,
    pub key_path: Option<String>,
    pub certificate_expires_at_ms: Option<i64>,
    pub checks: Vec<RemoteAccessCheck>,
    pub tested_at_ms: Option<i64>,
    pub last_outside_visit_at_ms: Option<i64>,
}
