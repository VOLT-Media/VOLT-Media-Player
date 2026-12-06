use serde::{Deserialize, Serialize};

use crate::identity::access::Role;
use crate::identity::ids::UserId;
use crate::identity::policy::UserPolicy;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: UserId,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAccount {
    pub profile: UserProfile,
    pub policy: UserPolicy,
}
