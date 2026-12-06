pub const LOAD_CURRENT_DEVICE_QUERY: &str = r#"
query LoadCurrentDevice($activeWithinMs: Int) {
  currentDevice {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
    activePlaybackSessions(activeWithinMs: $activeWithinMs) {
      session {
        id
        deviceId
        playableRef
        state
        positionMs
        isPaused
        isMuted
        volumeLevel
        updatedAtMs
        lastActivityAtMs
        activeLeaseId
        activeLeaseExpiresAtMs
      }
      lease {
        id
        playbackSessionId
        routeScope
        mediaTimeOriginMs
        requestedPositionMs
        expiresAtMs
      }
      delivery {
        fileUrl
        masterManifestUrl
        variantManifestUrl
      }
    }
  }
}
"#;

pub const LOAD_DEVICE_QUERY: &str = r#"
query LoadDevice($deviceId: String!, $activeWithinMs: Int) {
  device(deviceId: $deviceId) {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
    activePlaybackSessions(activeWithinMs: $activeWithinMs) {
      session {
        id
        deviceId
        playableRef
        state
        positionMs
        isPaused
        isMuted
        volumeLevel
        updatedAtMs
        lastActivityAtMs
        activeLeaseId
        activeLeaseExpiresAtMs
      }
      lease {
        id
        playbackSessionId
        routeScope
        mediaTimeOriginMs
        requestedPositionMs
        expiresAtMs
      }
      delivery {
        fileUrl
        masterManifestUrl
        variantManifestUrl
      }
    }
  }
}
"#;

pub const LOAD_DEVICES_QUERY: &str = r#"
query LoadDevices($activeWithinMs: Int) {
  currentDevice {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
    activePlaybackSessions(activeWithinMs: $activeWithinMs) {
      session {
        id
        deviceId
        playableRef
        state
        positionMs
        isPaused
        isMuted
        volumeLevel
        updatedAtMs
        lastActivityAtMs
        activeLeaseId
        activeLeaseExpiresAtMs
      }
      lease {
        id
        playbackSessionId
        routeScope
        mediaTimeOriginMs
        requestedPositionMs
        expiresAtMs
      }
      delivery {
        fileUrl
        masterManifestUrl
        variantManifestUrl
      }
    }
  }
  devices {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
    activePlaybackSessions(activeWithinMs: $activeWithinMs) {
      session {
        id
        deviceId
        playableRef
        state
        positionMs
        isPaused
        isMuted
        volumeLevel
        updatedAtMs
        lastActivityAtMs
        activeLeaseId
        activeLeaseExpiresAtMs
      }
      lease {
        id
        playbackSessionId
        routeScope
        mediaTimeOriginMs
        requestedPositionMs
        expiresAtMs
      }
      delivery {
        fileUrl
        masterManifestUrl
        variantManifestUrl
      }
    }
  }
}
"#;

pub const DEVICE_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchDeviceEvents($filter: DeviceEventFilterInput) {
  deviceEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    deviceId
    device {
      id
      name
      customName
      platform
      capabilities
      clientCapabilities {
        playableMediaTypes
        supportedCommands
        supportsMediaControl
        supportsPersistentIdentifier
        appStoreUrl
        iconUrl
      }
      sessions {
        id
        deviceId
        revoked
      }
    }
  }
}
"#;

pub const DEVICE_EVENT_HISTORY_QUERY: &str = r#"
query LoadDeviceEventHistory($input: DeviceEventHistoryInputType) {
  deviceEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    deviceId
    device {
      id
      name
      customName
      platform
      capabilities
      clientCapabilities {
        playableMediaTypes
        supportedCommands
        supportsMediaControl
        supportsPersistentIdentifier
        appStoreUrl
        iconUrl
      }
      sessions {
        id
        deviceId
        revoked
      }
    }
  }
}
"#;

pub const RENAME_CURRENT_DEVICE_MUTATION: &str = r#"
mutation RenameCurrentDevice($name: String!) {
  renameCurrentDevice(name: $name) {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
  }
}
"#;

pub const DELETE_DEVICE_MUTATION: &str = r#"
mutation DeleteDevice($input: DeleteDeviceInput!) {
  deleteDevice(input: $input) {
    deviceId
  }
}
"#;

pub const SET_DEVICE_CUSTOM_NAME_MUTATION: &str = r#"
mutation SetDeviceCustomName($input: SetDeviceCustomNameInput!) {
  setDeviceCustomName(input: $input) {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
  }
}
"#;

pub const UPDATE_DEVICE_CAPABILITIES_MUTATION: &str = r#"
mutation UpdateDeviceCapabilities($input: UpdateDeviceCapabilitiesInput!) {
  updateDeviceCapabilities(input: $input) {
    id
    name
    customName
    platform
    capabilities
    clientCapabilities {
      playableMediaTypes
      supportedCommands
      supportsMediaControl
      supportsPersistentIdentifier
      deviceProfile
      appStoreUrl
      iconUrl
    }
    sessions {
      id
      deviceId
      revoked
    }
  }
}
"#;
