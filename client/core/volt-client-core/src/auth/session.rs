use volt_model::identity::access::ViewerAccess;
use volt_model::identity::session::{SessionAuthenticationPayload, SessionSummary};
use volt_model::identity::user::UserAccount;

use crate::runtime::BrowserSessionState;

#[derive(Debug, Clone, Default)]
pub struct AuthState {
    viewer: Option<UserAccount>,
    session: Option<SessionSummary>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    access_token_expires_at_ms: Option<u64>,
    viewer_access: ViewerAccess,
}

impl AuthState {
    pub fn viewer(&self) -> Option<&UserAccount> {
        self.viewer.as_ref()
    }

    pub fn session(&self) -> Option<&SessionSummary> {
        self.session.as_ref()
    }

    pub fn access_token(&self) -> Option<&str> {
        self.access_token.as_deref()
    }

    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    pub fn access_token_expires_at_ms(&self) -> Option<u64> {
        self.access_token_expires_at_ms
    }

    pub fn viewer_access(&self) -> &ViewerAccess {
        &self.viewer_access
    }

    pub fn is_authenticated(&self) -> bool {
        self.viewer.is_some() && self.session.is_some() && self.access_token.is_some()
    }

    pub fn seed_authenticated(&mut self, payload: SessionAuthenticationPayload) {
        self.viewer = Some(payload.viewer);
        self.session = Some(payload.session);
        self.access_token = Some(payload.access_token);
        self.refresh_token = Some(payload.refresh_token);
        self.access_token_expires_at_ms = Some(payload.access_token_expires_at.0);
        self.viewer_access = payload.access;
    }

    pub fn seed_browser_authenticated(&mut self, payload: BrowserSessionState) {
        self.viewer = Some(payload.viewer);
        self.session = Some(payload.session);
        self.access_token = Some(payload.access_token);
        self.refresh_token = None;
        self.access_token_expires_at_ms = Some(payload.access_token_expires_at_ms);
        self.viewer_access = payload.access;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn authorization_header_value(&self) -> Option<String> {
        self.access_token().map(|token| format!("Bearer {token}"))
    }
}
