export type UserPolicy = {
  remote_access_allowed: boolean;
  playback_allowed: boolean;
  download_allowed: boolean;
  transcoding_allowed: boolean;
  max_active_sessions: number | null;
};

export type UserProfile = {
  id: string;
  username: string;
  display_name: string;
  role: "admin" | "operator" | "user" | "anonymous";
  disabled: boolean;
};

export type UserAccount = {
  profile: UserProfile;
  policy: UserPolicy;
};

export type ViewerAccess = {
  global: string[];
  libraries: Array<{ library_id: string; actions: string[] }>;
  devices: Array<{ device_id: string; actions: string[] }>;
  sessions: Array<{ session_id: string; actions: string[] }>;
};

export type SessionSummary = {
  id: string;
  user_id: string;
  device_id: string;
  authentication_method: "local_password" | "refresh_token" | "session_token" | "system";
  last_seen_at: number;
  revoked: boolean;
};

export type AuthSnapshot = {
  is_authenticated: boolean;
  viewer: UserAccount | null;
  access: ViewerAccess;
  session: SessionSummary | null;
  access_token: string | null;
  access_token_expires_at_ms: number | null;
};

export type ConnectionSnapshot = {
  state: "signed_out" | "restoring" | "ready" | "error";
  last_error: string | null;
  invalidated_scopes: string[];
};

export type PlayerShellSnapshot = {
  state: "unauthenticated" | "idle" | "unavailable";
};

export type OwnerBootstrapStatus = {
  allowed: boolean;
};

export type UserItemData = {
  itemRef: string;
  itemKind: "MOVIE" | "SERIES" | "EPISODE";
  itemId: string;
  isFavorite: boolean;
  personalRating?: number | null;
  played: boolean;
  playCount: number;
  lastPlayedAtMs: number | null;
  updatedAtMs: number;
};

export type PlayerUserItemData = {
  itemRef: string;
  isFavorite: boolean;
  personalRating?: number | null;
  played: boolean;
  playCount: number;
  lastPlayedAtMs: number | null;
  updatedAtMs: number;
};

export type LibraryRoot = {
  id: string;
  name: string;
  path: string;
  scanJobId: string;
};

export type IngestCandidate = {
  id: string;
  libraryRootId: string;
  ingestStatus: "DISCOVERED" | "RESOLVED" | "UNAVAILABLE";
  metadataStatus: "PENDING" | "COMPLETE" | "FAILED";
  discoveredAtMs: number;
  updatedAtMs: number;
  unavailableAtMs: number | null;
  mediaSource: MediaSource;
};

export type IngestCandidateConnection = {
  nodes: IngestCandidate[];
  totalCount: number;
};

export type LibraryScanReport = {
  rootId: string;
  discoveredSources: number;
  movedSources: number;
  changedSources: number;
  unavailableSources: number;
  unchangedSources: number;
  pendingProbeSources: number;
  ambiguousMoveFallbacksAttempted: number;
  ambiguousMoveFallbacksResolved: number;
};

export type MediaProbeReport = {
  attemptedSources: number;
  succeededSources: number;
  failedSources: number;
  lastProbedSourceId: string | null;
};

export type MetadataResolutionReport = {
  attemptedCandidates: number;
  resolvedMovies: number;
  resolvedEpisodes: number;
  failedCandidates: number;
  lastCandidateId: string | null;
};

export type SubtitleArtifactDeriveReport = {
  attemptedTracks: number;
  readyTracks: number;
  failedTracks: number;
  lastMediaSourceId: string | null;
};

export type SeekArtifactDeriveReport = {
  attemptedSources: number;
  readySources: number;
  failedSources: number;
  lastMediaSourceId: string | null;
};

export type TrickplayArtifactDeriveReport = {
  attemptedSources: number;
  readySources: number;
  failedSources: number;
  lastMediaSourceId: string | null;
};

export type SeekArtifactCounts = {
  ready: number;
  pending: number;
  failed: number;
};

export type MediaAudioTrack = {
  streamIndex: number;
  codec: string | null;
  language: string | null;
  channels: number | null;
  bitrateBps: number | null;
  sampleRateHz: number | null;
  bitDepth: number | null;
  channelLayout: string | null;
  isDefault: boolean;
  title: string | null;
};

export type MediaSubtitleTrack = {
  streamIndex: number;
  codec: string | null;
  language: string | null;
  isDefault: boolean;
  isForced: boolean;
  isSdh: boolean;
  title: string | null;
  deliveryKind: string;
};

export type MediaSourceTechnicalDetails = {
  durationMs: number | null;
  container: string | null;
  videoCodec: string | null;
  videoProfile: string | null;
  videoLevel: string | null;
  videoBitDepth: number | null;
  videoRefFrames: number | null;
  videoIsInterlaced: boolean | null;
  videoRotationDegrees: number | null;
  videoSampleAspectRatio: string | null;
  videoDisplayAspectRatio: string | null;
  videoIsAnamorphic: boolean | null;
  videoChromaSubsampling: string | null;
  width: number | null;
  height: number | null;
  frameRate: number | null;
  bitrateBps: number | null;
  audioTracks: MediaAudioTrack[];
  subtitleTracks: MediaSubtitleTrack[];
};

export type MediaSource = {
  id: string;
  libraryRootId: string;
  ownerKind: string | null;
  ownerId: string | null;
  path: string;
  relativePath: string;
  displayName: string;
  fileSizeBytes: number;
  modifiedAtMs: number;
  sourceSignatureScheme: string;
  sourceSignatureValue: string;
  availability: string;
  probeStatus: string;
  probeError: string | null;
  technicalDetails: MediaSourceTechnicalDetails | null;
};

export type PlaybackVideoCodecSupport = {
  codec: string;
  profiles: string[];
  maxLevel: string | null;
};

export type PlaybackAudioCodecSupport = {
  codec: string;
  maxChannels: number | null;
  maxBitrateBps?: number | null;
  maxSampleRateHz?: number | null;
  maxBitDepth?: number | null;
};

export type PlaybackProfile = {
  browserFamily: string;
  browserVersion: string | null;
  supportedDirectPlayContainers: string[];
  supportedVideoCodecs: PlaybackVideoCodecSupport[];
  supportedAudioCodecs: PlaybackAudioCodecSupport[];
  supportsNativeHls?: boolean;
  supportsManagedHls?: boolean;
  supportsPlaybackRate?: boolean;
  supportsPictureInPicture?: boolean;
  supportsAirPlay?: boolean;
  supportsNativeAudioTracks?: boolean;
  supportsTextSubtitles: boolean;
  supportsImageSubtitles: boolean;
  supportsHdr: boolean;
  supportsDolbyVision: boolean;
  supportedDolbyVisionProfiles?: { profile: number; maxLevel: number }[];
  maxWidth: number | null;
  maxHeight: number | null;
  maxVideoBitDepth?: number | null;
  maxVideoFrameRateMillifps?: number | null;
  maxVideoRefFrames?: number | null;
  supportsInterlacedVideo?: boolean | null;
  supportsVideoRotation?: boolean | null;
  supportsAnamorphicVideo?: boolean | null;
  maxBitrateBps: number | null;
  bandwidthHintBps: number | null;
  supportsHlsFmp4: boolean;
};

export type PlaybackDecision = {
  id: string;
  mediaId: string;
  recommendedMethod: "DIRECT_FILE" | "HLS_REMUX" | "HLS_TRANSCODE" | "UNSUPPORTED";
  candidateMethods: Array<"DIRECT_FILE" | "HLS_REMUX" | "HLS_TRANSCODE" | "UNSUPPORTED">;
  reasonCodes: string[];
  mediaSource:
    | {
        mediaSourceId: string;
        displayName: string;
      }
    | null;
  audioTracks: PlaybackAudioTrackOption[];
  audioTrackSwitchPolicy: PlaybackTrackSwitchPolicy;
  subtitleTracks: PlaybackSubtitleTrackOption[];
  transcodePlanSummary:
    | {
        required: boolean;
        videoMode: string;
        videoToneMapping: string | null;
        targetVideoRefFrames: number | null;
        targetVideoLevel: string | null;
        targetAudioBitrateBps: number | null;
        targetAudioSampleRateHz: number | null;
        targetAudioChannels: number | null;
        audioMode: string;
      }
    | null;
};

export type PlaybackAudioTrackOption = {
  streamIndex: number;
  codec: string | null;
  language: string | null;
  channels: number | null;
  bitrateBps: number | null;
  sampleRateHz: number | null;
  bitDepth: number | null;
  channelLayout: string | null;
  isDefault: boolean;
  title: string | null;
};

export type PlaybackTrackSwitchPolicy = "SEAMLESS" | "RESTART_PLAYBACK";
export type PlaybackSubtitleRenderMode = "NATIVE_TEXT" | "BURN_IN" | "UNSUPPORTED";

export type PlaybackSubtitleTrackOption = {
  streamIndex: number;
  codec: string | null;
  language: string | null;
  isDefault: boolean;
  isForced: boolean;
  isSdh: boolean;
  title: string | null;
  deliveryKind: string;
  status: "READY" | "PENDING" | "UNAVAILABLE";
  renderMode?: PlaybackSubtitleRenderMode;
  switchPolicy?: PlaybackTrackSwitchPolicy;
  requiresTranscode: boolean;
  deliveryUrl: string | null;
};

export type SeekAlignment = "KEYFRAME" | "APPROXIMATE";

export type PlaybackBookmark = {
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
  positionMs: number;
  runtimeMs: number | null;
  updatedAtMs: number;
  resumable: boolean;
};

export type PlaybackSession = {
  id: string;
  authSessionId: string;
  userId: string;
  deviceId: string;
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
  mediaSourceId: string;
  selectedMethod: "DIRECT_FILE" | "HLS_REMUX" | "HLS_TRANSCODE" | "UNSUPPORTED";
  state: "CREATED" | "STARTING" | "READY" | "ACTIVE" | "SEEKING" | "IDLE" | "ENDED" | "FAILED";
  positionMs: number;
  runtimeMs: number | null;
  selectedAudioTrackIndex: number | null;
  selectedSubtitleTrackIndex: number | null;
  startedAtMs: number;
  updatedAtMs: number;
  lastActivityAtMs: number;
  stoppedAtMs: number | null;
  workerAttached: boolean;
  terminalFailureSummary: string | null;
  activeLeaseId: string | null;
  activeLeaseExpiresAtMs: number | null;
};

export type StreamLease = {
  id: string;
  playbackSessionId: string;
  routeScope: "FILE" | "HLS";
  mediaTimeOriginMs: number;
  requestedPositionMs: number;
  createdAtMs: number;
  lastAccessedAtMs: number;
  expiresAtMs: number;
};

export type StreamDeliveryUrls = {
  fileUrl: string | null;
  masterManifestUrl: string | null;
  variantManifestUrl: string | null;
};

export type PlaybackStartPayload = {
  session: PlaybackSession;
  lease: StreamLease;
  delivery: StreamDeliveryUrls;
  audioTracks: PlaybackAudioTrackOption[];
  audioTrackSwitchPolicy: PlaybackTrackSwitchPolicy;
  subtitleTracks: PlaybackSubtitleTrackOption[];
  clientStartOffsetMs: number;
  bookmarkPositionMs: number | null;
  seekAlignment: SeekAlignment | null;
};

export type PlaybackSeekPayload = {
  session: PlaybackSession;
  lease: StreamLease;
  delivery: StreamDeliveryUrls;
  audioTracks: PlaybackAudioTrackOption[];
  audioTrackSwitchPolicy: PlaybackTrackSwitchPolicy;
  subtitleTracks: PlaybackSubtitleTrackOption[];
  clientStartOffsetMs: number;
  bookmarkPositionMs: number | null;
  seekAlignment: SeekAlignment | null;
};

export type MovieSummary = {
  id: string;
  libraryRootId: string;
  title: string;
  releaseYear: number | null;
  metadataComplete: boolean;
};

export type MovieConnection = {
  nodes: MovieSummary[];
  totalCount: number;
};

export type MovieDetail = {
  id: string;
  libraryRootId: string;
  title: string;
  summary: string | null;
  releaseYear: number | null;
  metadataComplete: boolean;
  mediaSources: MediaSource[];
};

export type SeriesSummary = {
  id: string;
  libraryRootId: string;
  title: string;
  metadataComplete: boolean;
};

export type EpisodeDetail = {
  id: string;
  seriesId: string;
  seasonId: string;
  title: string;
  episodeNumber: number;
  summary: string | null;
  runtimeMs: number | null;
  metadataComplete: boolean;
  mediaSources: MediaSource[];
};

export type SeasonDetail = {
  id: string;
  seriesId: string;
  seasonNumber: number;
  title: string;
  episodes: EpisodeDetail[];
};

export type SeriesDetail = {
  id: string;
  libraryRootId: string;
  title: string;
  summary: string | null;
  metadataComplete: boolean;
  seasons: SeasonDetail[];
};

export type SeriesConnection = {
  nodes: SeriesSummary[];
  totalCount: number;
};

export type PlayerLibraryKind = "MOVIES" | "SERIES" | "MIXED";

export type PlayerTitleKind = "MOVIE" | "SERIES";

export type PlayerLibrary = {
  id: string;
  name: string;
  slug: string;
  kind: PlayerLibraryKind;
  /** Music libraries open in the music player, not a title grid. */
  isMusic?: boolean;
  collectionType?: string | null;
};

/** True for a library that holds music. */
export function isMusicLibrary(library: { kind?: string | null; isMusic?: boolean }): boolean {
  return Boolean(library.isMusic) || library.kind?.toLowerCase() === "music";
}

/** True for a library of books and audiobooks, which has its own pages. */
export function isBooksLibrary(library: { collectionType?: string | null }): boolean {
  return library.collectionType?.toLowerCase() === "books";
}

export type PlayerTitleCard = {
  titleRef: string;
  titleId: string;
  kind: PlayerTitleKind;
  title: string;
  titleSlug: string;
  playableRef: string | null;
  runtimeMs: number | null;
  bookmark: PlaybackBookmark | null;
  resumeEntry: ContinueWatchingEntry | null;
  nextUpEntry: PlayerNextUpEntry | null;
  summary: string | null;
  subtitle: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  /** Upload date (YYYY-MM-DD) of a downloaded video. */
  releaseDate?: string | null;
  userData: PlayerUserItemData | null;
};

export type ContinueWatchingEntry = {
  playableRef: string;
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
  libraryId: string;
  librarySlug: string;
  titleSlug: string;
  seasonSlug: string | null;
  title: string;
  playableTitle: string;
  subtitle: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  userData: PlayerUserItemData | null;
  positionMs: number;
  runtimeMs: number | null;
  updatedAtMs: number;
  resumable: boolean;
};

export type PlayerNextUpEntry = {
  playableRef: string;
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
  libraryId: string;
  librarySlug: string;
  titleSlug: string;
  seasonSlug: string | null;
  title: string;
  playableTitle: string;
  subtitle: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  userData: PlayerUserItemData | null;
  runtimeMs: number | null;
};

export type PlayerRecentRail = {
  library: PlayerLibrary;
  items: PlayerTitleCard[];
};

export type PlayerHome = {
  libraries: PlayerLibrary[];
  continueWatching: ContinueWatchingEntry[];
  nextUp: PlayerNextUpEntry[];
  recentRails: PlayerRecentRail[];
};

export type LibraryExternalVideo = {
  id: string;
  title: string;
  url: string;
  channel?: string | null;
  thumbnailUrl?: string | null;
};

export type PlayerLibraryPage = {
  externalVideos?: LibraryExternalVideo[];
  library: PlayerLibrary;
  items: PlayerTitleCard[];
  totalCount: number;
};

export type PlayerSeasonSummary = {
  seasonId: string;
  seasonSlug: string;
  seasonNumber: number;
  title: string;
  episodeCount: number;
};

export type PlayerMediaInfo = {
  width?: number | null;
  height?: number | null;
  videoCodec?: string | null;
  videoBitDepth?: number | null;
  frameRate?: number | null;
  bitrateBps?: number | null;
  audio: { language?: string | null; codec?: string | null; profile?: string | null; channels?: number | null; title?: string | null }[];
  subtitles: { language?: string | null; title?: string | null; isForced: boolean; isSdh: boolean }[];
};

export type PlayerTitleDetail = {
  runtimeMs?: number | null;
  mediaFeatures?: string[];
  metadata?: {
    logoUrl?: string | null;
    year?: number | null;
    genres?: string[];
    officialRating?: string | null;
    combinedRating?: number | null;
    ratings?: { source: string; normalized: number }[];
    mediaInfo?: PlayerMediaInfo | null;
  };
  library: PlayerLibrary;
  titleRef: string;
  titleId: string;
  kind: PlayerTitleKind;
  title: string;
  titleSlug: string;
  summary: string | null;
  subtitle: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  userData: PlayerUserItemData | null;
  metadataComplete: boolean;
  playableRef: string | null;
  bookmark: PlaybackBookmark | null;
  resumeEntry: ContinueWatchingEntry | null;
  nextUpEntry: PlayerNextUpEntry | null;
  seasons: PlayerSeasonSummary[];
};

export type PlayerEpisodeEntry = {
  imageUrl?: string | null;
  episodeId: string;
  playableRef: string;
  title: string;
  episodeNumber: number;
  summary: string | null;
  runtimeMs: number | null;
  bookmark: PlaybackBookmark | null;
  userData: PlayerUserItemData | null;
};

export type PlayerSeasonDetail = {
  library: PlayerLibrary;
  titleRef: string;
  titleId: string;
  title: string;
  titleSlug: string;
  summary: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  seasonId: string;
  seasonSlug: string;
  seasonNumber: number;
  seasonTitle: string;
  resumeEntry: ContinueWatchingEntry | null;
  nextUpEntry: PlayerNextUpEntry | null;
  episodes: PlayerEpisodeEntry[];
};

export type PlayerChapter = {
  title: string | null;
  startPositionMs: number;
  endPositionMs: number | null;
};

export type PlayerAdjacentPlayable = {
  playableRef: string;
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
};

export type PlayerPlayable = {
  playableRef: string;
  itemKind: "MOVIE" | "EPISODE";
  itemId: string;
  mediaId: string;
  library: PlayerLibrary;
  titleRef: string;
  titleId: string;
  title: string;
  titleSlug: string;
  seasonSlug: string | null;
  displayTitle: string;
  subtitle: string | null;
  summary: string | null;
  posterUrl: string | null;
  backdropUrl?: string | null;
  userData: PlayerUserItemData | null;
  bookmark: PlaybackBookmark | null;
  runtimeMs: number | null;
  chapters: PlayerChapter[];
  nextUpEntry: PlayerNextUpEntry | null;
  previousPlayable: PlayerAdjacentPlayable | null;
  nextPlayable: PlayerAdjacentPlayable | null;
  previousPlayableRef: string | null;
  nextPlayableRef: string | null;
};

export type PlaybackAttachStrategy = "native_hls" | "hls_js" | "direct_file";

export type PlaybackControllerPhase =
  | "idle"
  | "starting"
  | "playing"
  | "paused"
  | "seeking"
  | "recovering"
  | "failed"
  | "stopped";

export type PlaybackBufferedRange = {
  startMs: number;
  endMs: number;
};

export type PlaybackControllerError = {
  message: string;
  recoverable: boolean;
  code?: string | null;
};

export type PlaybackControllerSnapshot = {
  playable: PlayerPlayable | null;
  decision: PlaybackDecision | null;
  playback: PlaybackStartPayload | null;
  attachStrategy: PlaybackAttachStrategy | null;
  phase: PlaybackControllerPhase;
  paused: boolean;
  logicalPositionMs: number;
  logicalRuntimeMs: number | null;
  scrubPreviewPositionMs: number | null;
  pendingDirectSeekPositionMs: number | null;
  bufferedRanges: PlaybackBufferedRange[];
  playbackRate: number;
  qualityPreference?: string;
  selectedAudioTrackIndex: number | null;
  selectedSubtitleTrackIndex: number | null;
  currentChapterIndex: number | null;
  error: PlaybackControllerError | null;
  seekAlignment: SeekAlignment | null;
  playbackActionRequired: boolean;
  chromeVisible: boolean;
  chromePinned: boolean;
  nextUpEntry: PlayerNextUpEntry | null;
  autoplayNextEnabled: boolean;
  autoplayNextCanceled: boolean;
  nextUpVisible: boolean;
  nextUpCountdownMs: number | null;
  playbackGeneration: number;
  mediaMountVersion: number;
  desiredMediaTimeMs: number | null;
  pendingClientOffsetMs: number | null;
};

export type RuntimeEvent = {
  /** Scopes changed by this event, distinct from accumulated pending invalidations. */
  changedScopes?: string[];
  kind:
    | "auth_changed"
    | "data_invalidated"
    | "connection_state_changed"
    | "player_shell_changed"
    | "playback_controller_changed";
  authSnapshot: AuthSnapshot;
  connectionSnapshot: ConnectionSnapshot;
  playerShellSnapshot: PlayerShellSnapshot;
  playbackControllerSnapshot: PlaybackControllerSnapshot;
};

export type DeviceRegistration = {
  clientDeviceId: string;
  name: string;
  platform: string;
};
