pub const LOAD_VIEWER_QUERY: &str = r#"
query LoadViewer {
  viewer {
    id
    username
    displayName
    disabled
    role
    policy {
      remoteAccessAllowed
      playbackAllowed
      downloadAllowed
      transcodingAllowed
      maxActiveSessions
    }
    access {
      global
      libraries {
        libraryId
        actions
      }
      devices {
        deviceId
        actions
      }
      sessions {
        sessionId
        actions
      }
    }
  }
  session {
    id
    userId
    deviceId
    authentication
    lastSeenAtMs
    revoked
    device {
      id
      name
      platform
    }
  }
}
"#;

pub const LOAD_CURRENT_SESSION_QUERY: &str = r#"
query LoadCurrentSession {
  session {
    id
    userId
    deviceId
    authentication
    lastSeenAtMs
    revoked
    device {
      id
      name
      platform
    }
  }
}
"#;

pub const LOAD_SESSIONS_QUERY: &str = r#"
query LoadSessions {
  sessions {
    id
    userId
    deviceId
    authentication
    lastSeenAtMs
    revoked
    device {
      id
      name
      platform
    }
  }
}
"#;

pub const SESSION_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchSessionEvents($filter: SessionEventFilterInput) {
  sessionEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    userId
    sessionId
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
      device {
        id
        name
        platform
      }
    }
    revokedSessionCount
    exceptSessionId
  }
}
"#;

pub const SESSION_EVENT_HISTORY_QUERY: &str = r#"
query LoadSessionEventHistory($input: SessionEventHistoryInputType) {
  sessionEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    userId
    sessionId
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
      device {
        id
        name
        platform
      }
    }
    revokedSessionCount
    exceptSessionId
  }
}
"#;

pub const REFRESH_SESSION_MUTATION: &str = r#"
mutation RefreshSession($input: RefreshSessionInput!) {
  refreshSession(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
      access {
        global
        libraries {
          libraryId
          actions
        }
        devices {
          deviceId
          actions
        }
        sessions {
          sessionId
          actions
        }
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    refreshToken
    accessTokenExpiresAtMs
  }
}
"#;

pub const SIGN_OUT_MUTATION: &str = r#"
mutation SignOut($sessionId: String) {
  signOut(sessionId: $sessionId)
}
"#;

pub const CHANGE_MY_PASSWORD_MUTATION: &str = r#"
mutation ChangeMyPassword($input: ChangeMyPasswordInput!) {
  changeMyPassword(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
      access {
        global
        libraries {
          libraryId
          actions
        }
        devices {
          deviceId
          actions
        }
        sessions {
          sessionId
          actions
        }
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    refreshToken
    accessTokenExpiresAtMs
  }
}
"#;
