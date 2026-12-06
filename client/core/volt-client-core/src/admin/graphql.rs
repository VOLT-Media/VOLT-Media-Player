pub const ADMIN_USER_FIELDS: &str = "id username displayName disabled role isOwner";

pub const LOAD_ADMIN_USERS_QUERY: &str = r#"
query LoadAdminUsers {
  users {
    id
    username
    displayName
    disabled
    role
    isOwner
    profileSettings { ageGroup pinEnabled }
  }
}
"#;

pub const CREATE_USER_MUTATION: &str = r#"
mutation CreateUser($input: CreateUserInput!) {
  createUser(input: $input) {
    id
    username
    displayName
    disabled
    role
    isOwner
    profileSettings { ageGroup pinEnabled }
  }
}
"#;

pub const SET_USER_ROLE_MUTATION: &str = r#"
mutation SetUserRole($userId: String!, $role: AssignableRoleType!) {
  setUserRole(userId: $userId, role: $role) {
    id
    username
    displayName
    disabled
    role
    isOwner
    profileSettings { ageGroup pinEnabled }
  }
}
"#;

pub const SET_USER_DISABLED_MUTATION: &str = r#"
mutation SetUserDisabled($userId: String!, $disabled: Boolean!) {
  setUserDisabled(userId: $userId, disabled: $disabled) {
    id
    username
    displayName
    disabled
    role
    isOwner
    profileSettings { ageGroup pinEnabled }
  }
}
"#;

pub const SET_USER_PASSWORD_MUTATION: &str = r#"
mutation SetUserPassword($input: SetUserPasswordInput!) {
  setUserPassword(input: $input)
}
"#;

pub const LOAD_CLIENTS_QUERY: &str = r#"
query LoadClients {
  clients {
    id
    clientDeviceId
    name
    platform
    state
    pairingCode
    requestedAt
    decidedAt
    lastSeenAt
    remoteAddress
    decidedBy {
      id
      username
      displayName
    }
  }
}
"#;

pub const APPROVE_CLIENT_MUTATION: &str = r#"
mutation ApproveClient($id: ID, $pairingCode: String) {
  approveClient(id: $id, pairingCode: $pairingCode) {
    id
    name
    state
  }
}
"#;

pub const DENY_CLIENT_MUTATION: &str = r#"
mutation DenyClient($id: ID!) {
  denyClient(id: $id) {
    id
    name
    state
  }
}
"#;

pub const REVOKE_CLIENT_MUTATION: &str = r#"
mutation RevokeClient($id: ID!) {
  revokeClient(id: $id) {
    id
    name
    state
  }
}
"#;

pub const LOAD_SERVER_ACCESS_POLICY_QUERY: &str = r#"
query LoadServerAccessPolicy {
  serverAccessPolicy {
    accountCreationAllowed
    trustLoopbackClients
  }
}
"#;

pub const SET_SERVER_ACCESS_POLICY_MUTATION: &str = r#"
mutation SetServerAccessPolicy($input: ServerAccessPolicyInput!) {
  setServerAccessPolicy(input: $input) {
    id
    accountCreationAllowed
  }
}
"#;

/// Metadata provider health for the status page. Loaded separately from the
/// server identity so a provider error never hides the server name/version.
pub const LOAD_METADATA_PROVIDER_STATUS_QUERY: &str = r#"
query LoadMetadataProviderStatus {
  metadataProviderStatus {
    provider
    state
    healthy
    enrolled
    message
    lastRegistrationErrorCode
  }
}
"#;

pub const LOAD_ADMIN_LIBRARIES_QUERY: &str = r#"
query LoadAdminLibraries {
  libraryRootPipelineSummaries {
    root {
      id
      name
      path
      collectionType
      enabled
      scanJobId
    }
    ingestCounts {
      total
      discovered
      resolved
      unavailable
    }
    metadataCounts {
      pending
      complete
      failed
    }
  }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT_FIELDS: &str = "id clientDeviceId name platform state pairingCode requestedAt decidedAt lastSeenAt remoteAddress";

    #[test]
    fn user_documents_select_the_owner_flag() {
        for document in [
            LOAD_ADMIN_USERS_QUERY,
            CREATE_USER_MUTATION,
            SET_USER_ROLE_MUTATION,
            SET_USER_DISABLED_MUTATION,
        ] {
            for field in ADMIN_USER_FIELDS.split_whitespace() {
                assert!(document.contains(field), "{field} missing from {document}");
            }
        }
    }

    #[test]
    fn client_documents_select_every_client_field() {
        for field in CLIENT_FIELDS.split_whitespace() {
            assert!(LOAD_CLIENTS_QUERY.contains(field), "{field}");
        }
        assert!(APPROVE_CLIENT_MUTATION.contains("$pairingCode: String"));
        assert!(DENY_CLIENT_MUTATION.contains("denyClient(id: $id)"));
        assert!(REVOKE_CLIENT_MUTATION.contains("revokeClient(id: $id)"));
    }

    #[test]
    fn status_query_reads_identity_and_metadata_provider() {
        assert!(LOAD_METADATA_PROVIDER_STATUS_QUERY.contains("metadataProviderStatus"));
        assert!(LOAD_ADMIN_LIBRARIES_QUERY.contains("libraryRootPipelineSummaries"));
    }
}
