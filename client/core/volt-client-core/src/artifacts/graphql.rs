pub const LOAD_SUBTITLES_QUERY: &str = r#"
query LoadSubtitles($itemId: String!) {
  subtitles(itemId: $itemId) {
    id
    itemId
    mediaSourceId
    streamIndex
    codec
    language
    format
    title
    isDefault
    isForced
    isSdh
    isExternal
    deliveryKind
    status
    url
    failureSummary
    updatedAtMs
    failedAtMs
  }
}
"#;

pub const LOAD_TRICKPLAY_TILES_QUERY: &str = r#"
query LoadTrickplayTiles($itemId: String!, $mediaSourceId: String, $width: Int!) {
  trickplayTiles(itemId: $itemId, mediaSourceId: $mediaSourceId, width: $width) {
    itemId
    mediaSourceId
    status
    thumbnailWidthPx
    thumbnailHeightPx
    tileColumns
    tileRows
    intervalMs
    thumbnailCount
    tileCount
    tileUrlTemplate
    updatedAtMs
  }
}
"#;

pub const LOAD_SEEK_ARTIFACT_QUERY: &str = r#"
query LoadSeekArtifact($itemId: String!, $mediaSourceId: String) {
  seekArtifact(itemId: $itemId, mediaSourceId: $mediaSourceId) {
    itemId
    mediaSourceId
    status
    firstKeyframeMs
    lastKeyframeMs
    maxKeyframeGapMs
    updatedAtMs
    failedAtMs
  }
}
"#;

pub const DELETE_SUBTITLE_ARTIFACT_MUTATION: &str = r#"
mutation DeleteSubtitleArtifact($input: DeleteSubtitleArtifactInputType!) {
  deleteSubtitleArtifact(input: $input) {
    deleted
    subtitles {
      id
      itemId
      mediaSourceId
      streamIndex
      language
      format
      title
      isExternal
      deliveryKind
      status
      url
    }
  }
}
"#;

pub const LOAD_SEEK_ARTIFACT_COUNTS_QUERY: &str = r#"
query LoadSeekArtifactCounts($rootId: String) {
  seekArtifactCounts(rootId: $rootId) {
    ready
    pending
    failed
  }
}
"#;

pub const DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION: &str = r#"
mutation DerivePendingSubtitleArtifacts($limit: Int) {
  derivePendingSubtitleArtifacts(limit: $limit) {
    attemptedTracks
    readyTracks
    failedTracks
    lastMediaSourceId
  }
}
"#;

pub const DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION: &str = r#"
mutation DerivePendingSeekArtifacts($limit: Int) {
  derivePendingSeekArtifacts(limit: $limit) {
    attemptedSources
    readySources
    failedSources
    lastMediaSourceId
  }
}
"#;

pub const DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION: &str = r#"
mutation DerivePendingTrickplayArtifacts($limit: Int) {
  derivePendingTrickplayArtifacts(limit: $limit) {
    attemptedSources
    readySources
    failedSources
    lastMediaSourceId
  }
}
"#;

pub const ARTIFACT_EVENTS_SUBSCRIPTION: &str = r#"
subscription ArtifactEvents($filter: ArtifactEventFilterInput) {
  artifactEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    rootId
    itemId
    mediaSourceId
    subtitleArtifacts {
      attemptedTracks
      readyTracks
      failedTracks
      lastMediaSourceId
    }
    subtitleArtifactUploaded {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    subtitleArtifactDeleted {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    seekArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    trickplayArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
  }
}
"#;

pub const ARTIFACT_EVENT_HISTORY_QUERY: &str = r#"
query LoadArtifactEventHistory($input: ArtifactEventHistoryInputType) {
  artifactEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    rootId
    itemId
    mediaSourceId
    subtitleArtifacts {
      attemptedTracks
      readyTracks
      failedTracks
      lastMediaSourceId
    }
    subtitleArtifactUploaded {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    subtitleArtifactDeleted {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    seekArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    trickplayArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
  }
}
"#;
