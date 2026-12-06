use serde::{Deserialize, Serialize};

use crate::common::time::TimestampMs;
use crate::identity::access::ViewerAccess;
use crate::identity::ids::{DeviceId, SessionId, UserId};
use crate::identity::user::UserAccount;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthenticationMethod {
    LocalPassword,
    RefreshToken,
    SessionToken,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub authentication_method: AuthenticationMethod,
    pub last_seen_at: TimestampMs,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAuthenticationPayload {
    pub viewer: UserAccount,
    pub access: ViewerAccess,
    pub session: SessionSummary,
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at: TimestampMs,
}
