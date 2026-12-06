use serde::{Deserialize, Serialize};

pub const SIGN_IN_FAILED_TOPIC: &str = "identity.sign_in_failed";
pub const REFRESH_FAILED_TOPIC: &str = "identity.refresh_failed";
pub const AUTHORIZATION_DENIED_TOPIC: &str = "security.authorization_denied";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInFailed {
    pub attempted_username: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshFailed {
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationDenied {
    pub reason_code: String,
    pub attempted_action: String,
}
