pub const PLAYABLE_VERSIONS_QUERY: &str = "
query PlayableVersions($playableRef: String!, $playbackProfile: PlaybackProfileInputType!) {
  playableVersions(playableRef: $playableRef, playbackProfile: $playbackProfile) {
    mediaSourceId
    fileName
    edition
    fileSizeBytes
    width
    height
    durationMs
    bitrateBps
    videoCodec
    mediaFeatures
    method
    isChosen
    isSelected
  }
}
";

pub const SET_PLAYABLE_VERSION_MUTATION: &str = "
mutation SetPlayableVersion($playableRef: String!, $mediaSourceId: String) {
  setPlayableVersion(playableRef: $playableRef, mediaSourceId: $mediaSourceId)
}
";

pub const LOAD_PLAYBACK_BOOKMARK_QUERY: &str = r#"
query LoadPlaybackBookmark($mediaId: String!) {
  playbackBookmark(mediaId: $mediaId) {
    itemKind
    itemId
    playableRef
    positionMs
    runtimeMs
    updatedAtMs
    resumable
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY: &str = r#"
query LoadPlaybackBookmarkForPlayable($playableRef: String!) {
  playbackBookmarkForPlayable(playableRef: $playableRef) {
    itemKind
    itemId
    playableRef
    positionMs
    runtimeMs
    updatedAtMs
    resumable
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const LOAD_PLAYABLE_FOR_WATCH_QUERY: &str = r#"
query LoadPlayableForWatch($playableRef: String!) {
  playableForWatch(playableRef: $playableRef) {
    playableRef
    itemKind
    itemId
    mediaId
    library {
      id
      name
      slug
      kind
    }
    titleRef
    titleId
    title
    titleSlug
    seasonSlug
    displayTitle
    subtitle
    summary
    posterUrl
    backdropUrl
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
    userData {
      itemRef
      itemKind
      itemId
      isFavorite
      personalRating
      played
      playCount
      lastPlayedAtMs
      updatedAtMs
    }
    runtimeMs
    chapters {
      title
      startPositionMs
      endPositionMs
    }
    nextUpEntry {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      runtimeMs
    }
    previousPlayable {
      playableRef
      itemKind
      itemId
    }
    nextPlayable {
      playableRef
      itemKind
      itemId
    }
    previousPlayableRef
    nextPlayableRef
    bookmark {
      itemKind
      itemId
      positionMs
      runtimeMs
      updatedAtMs
      resumable
    }
  }
}
"#;

pub const PLAYBACK_DECISION_QUERY: &str = r#"
query PlaybackDecision($input: PlaybackDecisionInputType!) {
  playbackDecision(input: $input) {
    id
    mediaId
    playableRef
    recommendedMethod
    candidateMethods
    reasonCodes
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
    mediaSource {
      mediaSourceId
      displayName
    }
    transcodePlanSummary {
      required
      videoMode
      videoToneMapping
      targetVideoRefFrames
      targetVideoLevel
      targetVideoWidth
      targetVideoHeight
      targetVideoBitrateBps
      targetAudioBitrateBps
      targetAudioSampleRateHz
      targetAudioChannels
      audioMode
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const PLAYBACK_DECISION_FOR_PLAYABLE_QUERY: &str = r#"
query PlaybackDecisionForPlayable($input: PlaybackDecisionForPlayableInputType!) {
  playbackDecisionForPlayable(input: $input) {
    id
    mediaId
    playableRef
    recommendedMethod
    candidateMethods
    reasonCodes
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
    mediaSource {
      mediaSourceId
      displayName
    }
    transcodePlanSummary {
      required
      videoMode
      videoToneMapping
      targetVideoRefFrames
      targetVideoLevel
      targetVideoWidth
      targetVideoHeight
      targetVideoBitrateBps
      targetAudioBitrateBps
      targetAudioSampleRateHz
      targetAudioChannels
      audioMode
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const ACTIVE_PLAYBACK_SESSIONS_QUERY: &str = r#"
query ActivePlaybackSessions($currentDeviceOnly: Boolean, $activeWithinMs: Int) {
  activePlaybackSessions(
    currentDeviceOnly: $currentDeviceOnly
    activeWithinMs: $activeWithinMs
  ) {
    session {
      id
      authSessionId
      userId
      deviceId
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    lease {
      id
      playbackSessionId
      routeScope
      mediaTimeOriginMs
      requestedPositionMs
      createdAtMs
      lastAccessedAtMs
      expiresAtMs
    }
    delivery {
      fileUrl
      masterManifestUrl
      variantManifestUrl
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY: &str = r#"
query ActivePlaybackSessionsForPlayable(
  $playableRef: String!
  $currentDeviceOnly: Boolean
  $activeWithinMs: Int
) {
  activePlaybackSessionsForPlayable(
    playableRef: $playableRef
    currentDeviceOnly: $currentDeviceOnly
    activeWithinMs: $activeWithinMs
  ) {
    session {
      id
      authSessionId
      userId
      deviceId
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    lease {
      id
      playbackSessionId
      routeScope
      mediaTimeOriginMs
      requestedPositionMs
      createdAtMs
      lastAccessedAtMs
      expiresAtMs
    }
    delivery {
      fileUrl
      masterManifestUrl
      variantManifestUrl
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const PLAYBACK_SESSION_QUERY: &str = r#"
query PlaybackSession($playbackSessionId: String!, $currentDeviceOnly: Boolean) {
  playbackSession(
    playbackSessionId: $playbackSessionId
    currentDeviceOnly: $currentDeviceOnly
  ) {
    id
    authSessionId
    userId
    deviceId
    itemKind
    itemId
    playableRef
    mediaSourceId
    selectedMethod
    state
    positionMs
    isPaused
    isMuted
    volumeLevel
    runtimeMs
    selectedAudioTrackIndex
    selectedSubtitleTrackIndex
    startedAtMs
    updatedAtMs
    lastActivityAtMs
    stoppedAtMs
    workerAttached
    transcodeExecutionPath {
      mode
      stackKind
      deviceName
      devicePath
    }
    terminalFailureSummary
    activeLeaseId
    activeLeaseExpiresAtMs
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const START_PLAYBACK_MUTATION: &str = r#"
mutation StartPlayback($input: StartPlaybackInputType!) {
  startPlayback(input: $input) {
    bookmarkPositionMs
    clientStartOffsetMs
    seekAlignment
    lease {
      id
      playbackSessionId
      routeScope
      mediaTimeOriginMs
      requestedPositionMs
      createdAtMs
      lastAccessedAtMs
      expiresAtMs
    }
    delivery {
      fileUrl
      masterManifestUrl
      variantManifestUrl
    }
    session {
      id
      authSessionId
      userId
      deviceId
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const START_PLAYBACK_FOR_PLAYABLE_MUTATION: &str = r#"
mutation StartPlaybackForPlayable($input: StartPlaybackForPlayableInputType!) {
  startPlaybackForPlayable(input: $input) {
    bookmarkPositionMs
    clientStartOffsetMs
    seekAlignment
    lease {
      id
      playbackSessionId
      routeScope
      mediaTimeOriginMs
      requestedPositionMs
      createdAtMs
      lastAccessedAtMs
      expiresAtMs
    }
    delivery {
      fileUrl
      masterManifestUrl
      variantManifestUrl
    }
    session {
      id
      authSessionId
      userId
      deviceId
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const SEEK_PLAYBACK_MUTATION: &str = r#"
mutation SeekPlaybackSession($input: SeekPlaybackInputType!) {
  seekPlaybackSession(input: $input) {
    bookmarkPositionMs
    clientStartOffsetMs
    seekAlignment
    lease {
      id
      playbackSessionId
      routeScope
      mediaTimeOriginMs
      requestedPositionMs
      createdAtMs
      lastAccessedAtMs
      expiresAtMs
    }
    delivery {
      fileUrl
      masterManifestUrl
      variantManifestUrl
    }
    session {
      id
      authSessionId
      userId
      deviceId
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    audioTracks {
      streamIndex
      codec
      language
      channels
      bitrateBps
      sampleRateHz
      bitDepth
      channelLayout
      isDefault
      title
    }
    audioTrackSwitchPolicy
    subtitleTracks {
      streamIndex
      codec
      language
      isDefault
      isForced
      isSdh
      title
      deliveryKind
      status
      renderMode
      switchPolicy
      requiresTranscode
      deliveryUrl
    }
  }
}
"#;

pub const REPORT_PLAYBACK_PROGRESS_MUTATION: &str = r#"
mutation ReportPlaybackProgress($input: PlaybackProgressInputType!) {
  reportPlaybackProgress(input: $input) {
    id
    authSessionId
    userId
    deviceId
    itemKind
    itemId
    playableRef
    mediaSourceId
    selectedMethod
    state
    positionMs
    isPaused
    isMuted
    volumeLevel
    runtimeMs
    selectedAudioTrackIndex
    selectedSubtitleTrackIndex
    startedAtMs
    updatedAtMs
    lastActivityAtMs
    stoppedAtMs
    workerAttached
    transcodeExecutionPath {
      mode
      stackKind
      deviceName
      devicePath
    }
    terminalFailureSummary
    activeLeaseId
    activeLeaseExpiresAtMs
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PING_PLAYBACK_SESSION_MUTATION: &str = r#"
mutation PingPlaybackSession($input: PingPlaybackSessionInputType!) {
  pingPlaybackSession(input: $input) {
    id
    authSessionId
    userId
    deviceId
    itemKind
    itemId
    playableRef
    mediaSourceId
    selectedMethod
    state
    positionMs
    isPaused
    isMuted
    volumeLevel
    runtimeMs
    selectedAudioTrackIndex
    selectedSubtitleTrackIndex
    startedAtMs
    updatedAtMs
    lastActivityAtMs
    stoppedAtMs
    workerAttached
    transcodeExecutionPath {
      mode
      stackKind
      deviceName
      devicePath
    }
    terminalFailureSummary
    activeLeaseId
    activeLeaseExpiresAtMs
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const END_PLAYBACK_SESSION_MUTATION: &str = r#"
mutation EndPlaybackSession($input: EndPlaybackSessionInputType!) {
  endPlaybackSession(input: $input) {
    id
    authSessionId
    userId
    deviceId
    itemKind
    itemId
    playableRef
    mediaSourceId
    selectedMethod
    state
    positionMs
    isPaused
    isMuted
    volumeLevel
    runtimeMs
    selectedAudioTrackIndex
    selectedSubtitleTrackIndex
    startedAtMs
    updatedAtMs
    lastActivityAtMs
    stoppedAtMs
    workerAttached
    transcodeExecutionPath {
      mode
      stackKind
      deviceName
      devicePath
    }
    terminalFailureSummary
    activeLeaseId
    activeLeaseExpiresAtMs
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION: &str = r#"
mutation SetPlaybackBookmarkPositionForPlayable($input: SetPlaybackBookmarkPositionForPlayableInputType!) {
  setPlaybackBookmarkPositionForPlayable(input: $input) {
    itemKind
    itemId
    playableRef
    positionMs
    runtimeMs
    updatedAtMs
    resumable
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PLAYBACK_EVENTS_SUBSCRIPTION: &str = r#"
subscription PlaybackEvents($filter: PlaybackEventFilterInput) {
  playbackEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    playbackSessionId
    itemKind
    itemId
    playableRef
    mediaSourceId
    method
    positionMs
    state
    isPaused
    isMuted
    volumeLevel
    session {
      id
      authSessionId
      userId
      deviceId
      authSession {
        id
        revoked
      }
      device {
        id
        name
      }
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PLAYBACK_EVENT_HISTORY_QUERY: &str = r#"
query PlaybackEventHistory($input: PlaybackEventHistoryInputType) {
  playbackEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    playbackSessionId
    itemKind
    itemId
    playableRef
    mediaSourceId
    method
    positionMs
    state
    isPaused
    isMuted
    volumeLevel
    session {
      id
      authSessionId
      userId
      deviceId
      authSession {
        id
        revoked
      }
      device {
        id
        name
      }
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PLAYBACK_SESSION_EVENTS_SUBSCRIPTION: &str = r#"
subscription PlaybackSessionEvents($playbackSessionId: String!) {
  playbackSessionEvents(playbackSessionId: $playbackSessionId) {
    sequence
    occurredAtMs
    eventKind
    playbackSessionId
    itemKind
    itemId
    playableRef
    mediaSourceId
    method
    positionMs
    state
    isPaused
    isMuted
    volumeLevel
    session {
      id
      authSessionId
      userId
      deviceId
      authSession {
        id
        revoked
      }
      device {
        id
        name
      }
      itemKind
      itemId
      playableRef
      mediaSourceId
      selectedMethod
      state
      positionMs
      isPaused
      isMuted
      volumeLevel
      runtimeMs
      selectedAudioTrackIndex
      selectedSubtitleTrackIndex
      startedAtMs
      updatedAtMs
      lastActivityAtMs
      stoppedAtMs
      workerAttached
      transcodeExecutionPath {
        mode
        stackKind
        deviceName
        devicePath
      }
      terminalFailureSummary
      activeLeaseId
      activeLeaseExpiresAtMs
      primaryArtwork {
        itemKind
        itemId
        libraryRootId
        imageType
        status
        source
        url
        contentType
        contentLengthBytes
      }
    }
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION: &str = r#"
subscription PlaybackBookmarkEvents($filter: PlaybackBookmarkEventFilterInput) {
  playbackBookmarkEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    itemKind
    itemId
    playableRef
    positionMs
    runtimeMs
    resumable
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY: &str = r#"
query PlaybackBookmarkEventHistory($input: PlaybackBookmarkEventHistoryInputType) {
  playbackBookmarkEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    itemKind
    itemId
    playableRef
    positionMs
    runtimeMs
    resumable
    primaryArtwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;
