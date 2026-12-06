pub const LOAD_OPERATIONS_DASHBOARD_QUERY: &str = r#"
query LoadOperationsDashboard {
  operationsDashboard {
    generatedAtMs
    resources {
      cpuPercent
      memoryUsedBytes
      memoryTotalBytes
      diskUsedBytes
      diskTotalBytes
      rxBytesPerSec
      txBytesPerSec
    }
    requests {
      requestsPerMinute
      errorsPerMinute
      p50DurationMs
      p95DurationMs
    }
    health {
      databaseOk
      samplerHealthy
      exporterEnabled
      lastSamplerErrorAtMs
      lastSuccessfulFlushAtMs
    }
    streaming {
      activeDirectFileSessions
      activeHlsRemuxSessions
      activeHlsTranscodeSessions
      activeHlsWorkers
      workerLimit
      workspaceUsageBytes
      workspaceBudgetBytes
      hlsWorkerReadyLatencyMs
      transcodeStartsTotal
      transcodeFailuresTotal
      seekRestartsTotal
      seekArtifactsReady
      seekArtifactsPending
      seekArtifactsFailed
      seekArtifactFailuresTotal
      workerCapacityRejectionsTotal
      subtitleArtifactFailuresTotal
      hlsWorkspaceCleanupsTotal
    }
  }
}
"#;

pub const LOAD_EVENT_LOG_STATS_QUERY: &str = r#"
query LoadEventLogStats {
  eventLogStats {
    retainedEventCount
    oldestRetainedSequence
    oldestRetainedOccurredAtMs
    newestRetainedSequence
    newestRetainedOccurredAtMs
    nextLiveSequence
    databaseFileSizeBytes
  }
}
"#;

pub const LOAD_RESOURCE_HISTORY_QUERY: &str = r#"
query LoadResourceHistory($input: OperationsHistoryInputType!) {
  resourceHistory(input: $input) {
    resolution
    points {
      occurredAtMs
      cpuPercent
      memoryUsedBytes
      memoryTotalBytes
      diskUsedBytes
      diskTotalBytes
      rxBytesPerSec
      txBytesPerSec
    }
  }
}
"#;

pub const LOAD_REQUEST_HISTORY_QUERY: &str = r#"
query LoadRequestHistory($input: OperationsHistoryInputType!) {
  requestHistory(input: $input) {
    resolution
    points {
      occurredAtMs
      requestCount
      errorCount
      averageDurationMs
      minDurationMs
      maxDurationMs
    }
  }
}
"#;

pub const LOAD_MEDIA_RUNTIME_STATUS_QUERY: &str = r#"
query LoadMediaRuntimeStatus {
  mediaRuntimeStatus {
    state
    lastValidatedAtMs
    probe {
      state
      backendKind
      binaryPath
      version
      hardwareAcceleration
      capabilities {
        canProbeSources
        canExtractEmbeddedTextSubtitles
        canHlsRemux
        canHlsTranscode
        canHardwareAccelerateHlsTranscode
        supportedHardwareAccelerations
      }
      lastErrorSummary
    }
    subtitleArtifacts {
      state
      backendKind
      binaryPath
      version
      hardwareAcceleration
      capabilities {
        canProbeSources
        canExtractEmbeddedTextSubtitles
        canHlsRemux
        canHlsTranscode
        canHardwareAccelerateHlsTranscode
        supportedHardwareAccelerations
      }
      lastErrorSummary
    }
    streamWorker {
      state
      backendKind
      binaryPath
      version
      hardwareAcceleration
      capabilities {
        canProbeSources
        canExtractEmbeddedTextSubtitles
        canHlsRemux
        canHlsTranscode
        canHardwareAccelerateHlsTranscode
        supportedHardwareAccelerations
      }
      lastErrorSummary
    }
  }
}
"#;

pub const LOAD_HARDWARE_ACCELERATION_STATUS_QUERY: &str = r#"
query LoadHardwareAccelerationStatus {
  hardwareAccelerationStatus {
    state
    policyMode
    forcedStackKind
    decodePolicy {
      hardwareDecodingCodecs
      enableDecodingColorDepth10Hevc
      enableDecodingColorDepth10Vp9
      enableDecodingColorDepth10HevcRext
      enableDecodingColorDepth12HevcRext
    }
    validationInProgress
    recommendation {
      executionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      selectionReason
      summary
    }
    stacks {
      stackKind
      validationState
      applicable
      deviceName
      devicePath
      supportsFullHardware
      supportsEncodeOnlyHybrid
      supportsH264Encode
      supportsHevcEncode
      supportsAv1Encode
      supportsResize
      supportsHdrTonemap
      supportsDeinterlace
      activeWorkers
      softLimit
      atCapacity
      quarantineUntilMs
      lastValidatedAtMs
      recentStartupFailures
      lastErrorSummary
    }
  }
}
"#;

pub const REVALIDATE_HARDWARE_ACCELERATION_MUTATION: &str = r#"
mutation RevalidateHardwareAcceleration {
  revalidateHardwareAcceleration {
    state
    policyMode
    validationInProgress
    recommendation {
      selectionReason
      summary
    }
  }
}
"#;

pub const SET_HARDWARE_ACCELERATION_POLICY_MUTATION: &str = r#"
mutation SetHardwareAccelerationPolicy($input: SetHardwareAccelerationPolicyInputType!) {
  setHardwareAccelerationPolicy(input: $input) {
    state
    policyMode
    forcedStackKind
    decodePolicy {
      hardwareDecodingCodecs
      enableDecodingColorDepth10Hevc
      enableDecodingColorDepth10Vp9
      enableDecodingColorDepth10HevcRext
      enableDecodingColorDepth12HevcRext
    }
    recommendation {
      executionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      selectionReason
      summary
    }
  }
}
"#;

pub const OPERATIONS_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchOperationsEvents($filter: OperationsEventFilterInput) {
  operationsEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    hardwareAccelerationStatus {
      policyMode
      decodePolicy {
        hardwareDecodingCodecs
      }
      recommendation {
        selectionReason
      }
    }
  }
}
"#;

pub const OPERATIONS_EVENT_HISTORY_QUERY: &str = r#"
query LoadOperationsEventHistory($input: OperationsEventHistoryInputType) {
  operationsEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    hardwareAccelerationStatus {
      policyMode
      decodePolicy {
        hardwareDecodingCodecs
      }
      recommendation {
        selectionReason
      }
    }
  }
}
"#;
