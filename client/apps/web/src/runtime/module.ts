import {
  normalizeFromUnknown,
  type AuthSnapshot,
  type ConnectionSnapshot,
  type DeviceRegistration,
  type IngestCandidateConnection,
  type LibraryRoot,
  type LibraryScanReport,
  type MediaProbeReport,
  type MediaSource,
  type MetadataResolutionReport,
  type MovieConnection,
  type MovieDetail,
  type MovieSummary,
  type OwnerBootstrapStatus,
  type UserItemData,
  type PlaybackAudioTrackOption,
  type PlaybackBufferedRange,
  type PlaybackControllerError,
  type PlaybackControllerPhase,
  type PlaybackControllerSnapshot,
  type PlaybackBookmark,
  type PlaybackDecision,
  type PlaybackProfile,
  type PlaybackSeekPayload,
  type PlaybackStartPayload,
  type PlaybackSubtitleTrackOption,
  type PlayerChapter,
  type PlayerEpisodeEntry,
  type PlayerHome,
  type PlayerLibrary,
  type PlayerLibraryPage,
  type PlayerNextUpEntry,
  type PlayerPlayable,
  type PlayerSeasonDetail,
  type PlayerSeasonSummary,
  type PlayerShellSnapshot,
  type PlayerTitleCard,
  type PlayerTitleDetail,
  type RuntimeEvent,
  type SeekArtifactCounts,
  type SeekArtifactDeriveReport,
  type SeriesConnection,
  type SeriesDetail,
  type SeriesSummary,
  type SubtitleArtifactDeriveReport,
} from "@volt/web-foundation";
import wasmBinaryUrl from "../../pkg/volt_client_wasm_bg.wasm?url";

import {
  BrowserPlaybackAdapter,
  BrowserStorageAdapter,
  BrowserTransportAdapter,
} from "./adapters";

export type {
  ContinueWatchingEntry,
  AuthSnapshot,
  ConnectionSnapshot,
  DeviceRegistration,
  IngestCandidateConnection,
  LibraryRoot,
  LibraryScanReport,
  MediaProbeReport,
  MediaSource,
  MetadataResolutionReport,
  MovieConnection,
  MovieDetail,
  MovieSummary,
  OwnerBootstrapStatus,
  UserItemData,
  PlaybackAudioTrackOption,
  PlaybackBufferedRange,
  PlaybackControllerError,
  PlaybackControllerPhase,
  PlaybackControllerSnapshot,
  PlaybackBookmark,
  PlaybackDecision,
  PlaybackProfile,
  PlaybackSeekPayload,
  PlaybackStartPayload,
  PlaybackSubtitleTrackOption,
  PlayerChapter,
  PlayerEpisodeEntry,
  PlayerHome,
  PlayerLibrary,
  PlayerLibraryPage,
  PlayerNextUpEntry,
  PlayerPlayable,
  PlayerSeasonDetail,
  PlayerSeasonSummary,
  PlayerShellSnapshot,
  PlayerTitleCard,
  PlayerTitleDetail,
  RuntimeEvent,
  SeekArtifactCounts,
  SeekArtifactDeriveReport,
  SeriesConnection,
  SeriesDetail,
  SeriesSummary,
  SubtitleArtifactDeriveReport,
  TrickplayArtifactDeriveReport,
} from "@volt/web-foundation";

export type VoltRuntimeLike = {
  subscribe(listener: (event: RuntimeEvent) => void): number;
  unsubscribe(listenerId: number): void;
  authSnapshot(): AuthSnapshot;
  connectionSnapshot(): ConnectionSnapshot;
  playerShellSnapshot(): PlayerShellSnapshot;
  playbackControllerSnapshot(): PlaybackControllerSnapshot;
  loadOwnerBootstrapStatus(): Promise<unknown>;
  maybeRestoreBrowserSession(): Promise<boolean>;
  bootstrapOwnerBrowser(
    username: string,
    displayName: string,
    password: string,
    device: DeviceRegistration,
  ): Promise<AuthSnapshot>;
  signInBrowser(
    username: string,
    password: string,
    device: DeviceRegistration,
    pin?: string,
    twoFactorCode?: string,
  ): Promise<AuthSnapshot>;
  /** Refresh the browser session; with `userId`, the server uses that
   * account's `volt_refresh_token.<userId>` cookie (multi-account). */
  refreshBrowserSession(userId?: string | null, pin?: string): Promise<AuthSnapshot>;
  loadLiveTv?(guide: boolean, refresh?: boolean): Promise<{liveTv: import("../live-tv").LiveTvGuide}>;
  kodiMenu?(sourceId: string, folder: string): Promise<{kodiMenu: import("../live-tv").KodiEntry[]}>;
  startLiveTv?(channelId: string): Promise<{startLiveTv: {id:string;streamUrl:string;channelName:string}}>;
  stopLiveTv?(sessionId: string): Promise<unknown>;
  prepareTrailer?(itemRef: string): Promise<{ prepareTrailer: { state: string; message?: string | null; streamUrl?: string | null; provider?: string | null } }>;
  loadTitleCredits?(itemId: string): Promise<{ titleCredits?: import("../people").TitleCredit[] | null }>;
  loadPlayableVersions?(playableRef: string, quality: string): Promise<{ playableVersions?: import("../title-versions").PlayableVersion[] | null }>;
  setPlayableVersion?(playableRef: string, mediaSourceId?: string | null): Promise<{ setPlayableVersion: boolean }>;
  searchPeople?(query: string, limit?: number): Promise<{ searchPeople?: import("../people").PersonMatch[] }>;
  loadPerson?(id: string): Promise<{ person?: import("../people").Person | null }>;
  lockProfile?(): Promise<boolean>;
  // Client authorisation and multi-account surface. Optional so older
  // runtimes (and test doubles) that predate it keep working.
  handshake?(clientDeviceId?: string | null): Promise<unknown>;
  normalizeHostInput?(input: string): unknown;
  setClientToken?(clientToken?: string | null): void;
  requestClientAuthorization?(device: DeviceRegistration): Promise<unknown>;
  clientAuthorizationStatus?(clientDeviceId: string): Promise<unknown>;
  loadServerIdentity?(): Promise<unknown>;
  createAccountBrowser?(
    username: string,
    displayName: string,
    password: string,
    device: DeviceRegistration,
  ): Promise<AuthSnapshot>;
  savedAccounts?(serverId: string): Promise<unknown>;
  rememberAccount?(account: unknown): Promise<unknown>;
  signOutSavedAccount?(serverId: string, userId: string): Promise<boolean>;
  removeSavedAccount?(serverId: string, userId: string): Promise<boolean>;
  signOutBrowser(sessionId?: string | null): Promise<boolean>;
  loadViewer(): Promise<unknown>;
  loadAuthProviders(): Promise<unknown>;
  loadUsers(): Promise<unknown>;
  loadUser(userId: string): Promise<unknown>;
  loadSessions(): Promise<unknown>;
  loadLibraryRoots(): Promise<unknown>;
  loadLibraryIngestCandidates(rootId?: string | null, page?: unknown): Promise<unknown>;
  loadEventHistory(options?: unknown): Promise<unknown>;
  loadLibraryEventHistory(input?: unknown): Promise<unknown>;
  loadArtifactEventHistory(input?: unknown): Promise<unknown>;
  loadPrimaryArtworkEventHistory(input: unknown): Promise<unknown>;
  loadCollectionEventHistory(input?: unknown): Promise<unknown>;
  loadDeviceEventHistory(input?: unknown): Promise<unknown>;
  loadSessionEventHistory(input?: unknown): Promise<unknown>;
  loadJobEventHistory(input?: unknown): Promise<unknown>;
  loadOperationsEventHistory(input?: unknown): Promise<unknown>;
  loadDisplayPreferencesEventHistory(input?: unknown): Promise<unknown>;
  loadUserItemDataEventHistory(input?: unknown): Promise<unknown>;
  loadPlaylistEventHistory(input?: unknown): Promise<unknown>;
  loadPlaybackEventHistory(input?: unknown): Promise<unknown>;
  loadPlaybackBookmarkEventHistory(input?: unknown): Promise<unknown>;
  loadPlayerLibraries(): Promise<unknown>;
  loadPlayerHome(): Promise<unknown>;
  loadPlayerSearch(query: string, page?: unknown, favoritesOnly?: boolean): Promise<unknown>;
  loadSavedLists?(): Promise<import("../saved-lists").SavedLists>;
  loadSavedList?(kind: "collection" | "playlist", id: string): Promise<{ collection?: import("../saved-lists").SavedList | null; playlist?: import("../saved-lists").SavedList | null }>;
  /** Runs one collection or playlist mutation, such as `addCollectionItems`, by name. */
  changeSavedList?(operation: string, input: unknown): Promise<unknown>;
  loadDiscoveryCatalog(kind: string, offset: number): Promise<unknown>;
  loadDiscoveryHome(kind?: string): Promise<unknown>;
  loadDiscoveryCategories?(kind?: string): Promise<unknown>;
  loadDiscoveryCategory?(categoryId: string, kind?: string): Promise<unknown>;
  loadDiscoveryNavigation(): Promise<unknown>;
  loadRecommendations(input: unknown): Promise<unknown>;
  recordRecommendationInteractions(events: unknown[]): Promise<unknown>;
  loadRecommendationInsights(): Promise<unknown>;
  loadRecommendationTarget(itemRef: string): Promise<unknown>;
  loadPlayerLibrary(librarySlug: string, page?: unknown): Promise<unknown>;
  loadPlayerLibraryTitles(librarySlug: string, titleRefs: string[]): Promise<{ playerLibraryTitles?: PlayerTitleCard[] }>;
  loadPlayerTitle(librarySlug: string, titleSlug: string): Promise<unknown>;
  loadPlayerSeason(
    librarySlug: string,
    titleSlug: string,
    seasonSlug: string,
  ): Promise<unknown>;
  loadPlayableForWatch(playableRef: string): Promise<unknown>;
  loadUserItemData(itemRef: string): Promise<{ userItemData: UserItemData }>;
  loadUserItemDataForPlayable(
    playableRef: string,
  ): Promise<{ userItemDataForPlayable: UserItemData }>;
  setUserItemFavorite(
    itemRef: string,
    isFavorite: boolean,
  ): Promise<{ setUserItemFavorite: UserItemData }>;
  setUserItemFavoriteForPlayable(
    playableRef: string,
    isFavorite: boolean,
  ): Promise<{ setUserItemFavoriteForPlayable: UserItemData }>;
  setUserItemPlayed(
    itemRef: string,
    played: boolean,
    lastPlayedAtMs?: number | null,
  ): Promise<{ setUserItemPlayed: UserItemData }>;
  /** Marks several movies or episodes, such as a whole season, in one step. */
  setUserItemsPlayed(itemRefs: string[], played: boolean): Promise<unknown>;
  setUserItemPlayedForPlayable(
    playableRef: string,
    played: boolean,
    lastPlayedAtMs?: number | null,
  ): Promise<{ setUserItemPlayedForPlayable: UserItemData }>;
  setUserItemRating(
    itemRef: string,
    personalRating?: number | null,
  ): Promise<{ setUserItemRating: UserItemData }>;
  setUserItemRatingForPlayable(
    playableRef: string,
    personalRating?: number | null,
  ): Promise<{ setUserItemRatingForPlayable: UserItemData }>;
  loadWatch(playableRef: string, startMode: "resume" | "beginning", quality?: string, trackPreferences?: TrackPreferences): Promise<unknown>;
  togglePause(): void;
  beginScrub(positionMs: number): void;
  updateScrub(positionMs: number): void;
  commitScrub(): Promise<unknown>;
  cancelScrub(): void;
  seekTo(positionMs: number): Promise<unknown>;
  seekRelative(deltaMs: number): Promise<unknown>;
  seekToChapter(chapterIndex: number): Promise<unknown>;
  setPlaybackRate(rate: number): Promise<unknown>;
  setPlaybackQuality(quality: string): Promise<unknown>;
  recoverPlaybackLease(leaseId: string, positionMs: number): Promise<unknown>;
  setAutoplayNextEnabled(enabled: boolean): Promise<unknown>;
  dismissNextUpForCurrentPlayable(): void;
  /** Follow a playlist: what plays after this title, or null for nothing. */
  setQueuedNext(playableRef: string, entry: PlayerNextUpEntry | null): void;
  clearQueuedNext(): void;
  playNextPlayable(trackPreferences?: TrackPreferences): Promise<unknown>;
  setAudioTrack(trackIndex?: number | null): Promise<unknown>;
  setSubtitleTrack(trackIndex?: number | null): Promise<unknown>;
  showChrome(): void;
  hideChrome(): void;
  setChromePinned(pinned: boolean): void;
  stopPlayback(): Promise<unknown>;
  bridgeMediaMounted(): void;
  bridgeManifestParsed(): void;
  bridgePlaybackStarted(): void;
  bridgePlaybackPaused(): void;
  bridgePlaybackActionRequired(message?: string | null): void;
  bridgePlaybackRecovering(message?: string | null): void;
  bridgePlaybackRecovered(): void;
  bridgePlaybackEnded(): void;
  bridgePlaybackFatalError(message: string, code?: string | null): void;
  bridgeTimeUpdate(currentTimeMs: number, bufferedEndMs: number): void;
  bridgeDirectSeekApplied(currentTimeMs: number): void;
  bridgeHlsFatalError(
    errorType: string,
    details?: string | null,
    statusCode?: number | null,
  ): void;
  bridgeHlsRecovered(): void;
  loadMovies(page?: unknown): Promise<unknown>;
  loadMovie(movieId: string): Promise<unknown>;
  loadSeriesList(page?: unknown): Promise<unknown>;
  loadSeriesDetail(seriesId: string): Promise<unknown>;
  loadPlaybackBookmark(mediaId: string): Promise<unknown>;
  playbackDecision(input: unknown): Promise<unknown>;
  loadActivePlaybackSessions(input: unknown): Promise<unknown>;
  loadActivePlaybackSessionsForPlayable(input: unknown): Promise<unknown>;
  loadPlaybackSession(input: unknown): Promise<unknown>;
  startPlayback(input: unknown): Promise<unknown>;
  seekPlaybackSession(input: unknown): Promise<unknown>;
  reportPlaybackProgress(input: unknown): Promise<unknown>;
  pingPlaybackSession(input: unknown): Promise<unknown>;
  endPlaybackSession(input: unknown): Promise<unknown>;
  loadAuditLog(filter?: unknown, page?: unknown): Promise<unknown>;
  loadOperationsDashboard(): Promise<unknown>;
  loadEventLogStats(): Promise<unknown>;
  loadResourceHistory(input: unknown): Promise<unknown>;
  loadRequestHistory(input: unknown): Promise<unknown>;
  setUserDisplayName(userId: string, displayName: string): Promise<unknown>;
  setUserRole(userId: string, role: string): Promise<unknown>;
  setUserDisabled(userId: string, disabled: boolean): Promise<unknown>;
  setUserPolicy(input: unknown): Promise<unknown>;
  changeMyPassword(currentPassword: string, newPassword: string): Promise<unknown>;
  setUserPassword(userId: string, newPassword: string): Promise<boolean>;
  revokeUserSessions(userId: string): Promise<number>;
  rotateJwtSigningKey(): Promise<boolean>;
  addLibraryRoot(name: string, path: string): Promise<unknown>;
  scanLibraryRoot(rootId: string): Promise<unknown>;
  probePendingLibrarySources(limit?: number): Promise<unknown>;
  resolvePendingLibraryMetadata(limit?: number): Promise<unknown>;
  derivePendingSubtitleArtifacts(limit?: number): Promise<unknown>;
  derivePendingSeekArtifacts(limit?: number): Promise<unknown>;
  derivePendingTrickplayArtifacts(limit?: number): Promise<unknown>;
  loadSeekArtifactCounts(rootId?: string | null): Promise<unknown>;
  setPlayerShellUnavailable(): void;
  setPlayerShellIdle(): void;
  subscriptionsUrl(): string;
  dispose(): void;
};

/** Languages to start a title with. Codes may be two or three letters. */
export type TrackPreferences = {
  audioLanguage: string | null;
  subtitleLanguage: string | null;
  subtitleMode: "off" | "always" | "foreign";
};

export function normalizeFromWasm<T>(value: unknown): T {
  return normalizeFromUnknown<T>(value);
}

export function invalidatesBrowse(event: RuntimeEvent): boolean {
  if (event.kind === "auth_changed") return true;
  if (event.kind !== "data_invalidated") return false;
  // Older runtimes and direct mutations have no delta; retain their refresh behavior.
  return !event.changedScopes || event.changedScopes.some(scope =>
    ["identity", "library", "library_roots", "playback", "personalization", "collections", "playlists", "artifacts", "artwork"].includes(scope));
}

/** Calls that rotate the browser refresh cookie. */
const SESSION_REFRESH_METHODS = new Set(["refreshBrowserSession", "maybeRestoreBrowserSession"]);
/** Calls that must not trigger a renewal first: auth itself, and synchronous player bridges. */
const SESSION_EXEMPT_METHOD = /^(signIn|signOut|lockProfile|bootstrapOwner|createAccount|refreshBrowserSession|maybeRestoreBrowserSession|bridge|dispose|authSnapshot|connectionSnapshot|playerShellSnapshot|playbackControllerSnapshot|subscriptionsUrl|setPlayerShell|showChrome|hideChrome|setChromePinned|togglePause|beginScrub|updateScrub|cancelScrub|dismissNextUp|setQueuedNext|clearQueuedNext)/;
/** Renew this long before the access token expires, so a request never races the expiry. */
export const SESSION_RENEW_MARGIN_MS = 5 * 60_000;

/**
 * Refresh tokens rotate on every use. Tabs that refresh at the same moment would
 * each send the same cookie, and every tab but the first would be signed out, so
 * refreshes take turns across tabs; each one then sends the latest cookie.
 */
export function withSessionRefreshLock<T>(run: () => T | Promise<T>): Promise<T> {
  const locks = typeof navigator !== "undefined" ? (navigator as Navigator & { locks?: LockManager }).locks : undefined;
  if (!locks?.request) return Promise.resolve(run());
  return locks.request("volt-browser-session-refresh", () => run()) as Promise<T>;
}

/**
 * Access tokens last hours while the refresh cookie lasts months. Without this, a
 * tab left open past the access token's lifetime was signed out on its next request.
 */
export function sessionNeedsRenewal(auth: AuthSnapshot | undefined, now = Date.now()): auth is AuthSnapshot {
  const expiresAt = auth?.access_token_expires_at_ms;
  return Boolean(auth?.is_authenticated && expiresAt && expiresAt - now <= SESSION_RENEW_MARGIN_MS);
}

export async function renewExpiringSession(runtime: VoltRuntimeLike, auth: AuthSnapshot | undefined, now = Date.now()): Promise<void> {
  if (!sessionNeedsRenewal(auth, now)) return;
  try {
    await withSessionRefreshLock(() => runtime.refreshBrowserSession(auth.viewer?.profile.id ?? null));
  } catch (error) {
    // The call that follows reports the real failure (and signs out if it must).
    console.warn("Volt could not renew the browser session", error);
  }
}

function isEmptyNavigation(value: unknown): boolean {
  const counts = (value as { discoveryNavigation?: Record<string, number> } | null)?.discoveryNavigation;
  return !!counts && Object.values(counts).every(count => count === 0);
}

export function wrapWasmRuntime(runtime: VoltRuntimeLike): VoltRuntimeLike {
  // Rust keeps an exclusive borrow for the entire async call. React can mount,
  // unmount and read snapshots while a request is pending, so these operations
  // stay in JavaScript; a single bridge receives authoritative Rust snapshots.
  const snapshotNames = [
    "authSnapshot", "connectionSnapshot", "playerShellSnapshot",
    "playbackControllerSnapshot", "subscriptionsUrl",
  ] as const;
  const snapshots = new Map<string, unknown>();
  for (const name of snapshotNames) {
    if (typeof runtime[name] === "function") {
      snapshots.set(name, normalizeFromWasm(runtime[name]()));
    }
  }
  const listeners = new Map<number, (event: RuntimeEvent) => void>();
  let nextListenerId = 1;
  let disposed = false;
  const browseMethods = new Set(["loadDiscoveryCategories", "loadDiscoveryCategory", "loadDiscoveryCatalog", "loadDiscoveryHome", "loadDiscoveryNavigation", "loadPlayerLibraries", "loadPlayerSearch", "searchPeople", "loadPlayerHome", "loadPlayerLibrary", "loadPlayerTitle", "loadPlayerSeason"]);
  const browseCache = new Map<string, { value: unknown; expires: number }>();
  let cacheEpoch = 0;
  let accessEpoch = 0;
  let accountEpoch = 0;
  const invalidateBrowse = () => { cacheEpoch += 1; browseCache.clear(); };
  // Someone signing in elsewhere, or a change to this viewer's permissions: reads start over.
  const accessChanged = () => { accessEpoch += 1; invalidateBrowse(); };
  // Another viewer is using this app: reads for the last one must never finish.
  const accountChanged = () => { accountEpoch += 1; accessChanged(); };
  runtime.subscribe?.((rawEvent) => {
    const event = normalizeFromWasm<RuntimeEvent>(rawEvent);
    const authAccessKey = (value: unknown) => {
      const auth = value as AuthSnapshot | undefined;
      return JSON.stringify([auth?.is_authenticated, auth?.viewer, auth?.access]);
    };
    const viewerKey = (value: unknown) => {
      const auth = value as AuthSnapshot | undefined;
      return JSON.stringify([auth?.is_authenticated, auth?.viewer?.profile?.id]);
    };
    const previousAuth = snapshots.get("authSnapshot");
    if (event.kind === "auth_changed" && viewerKey(event.authSnapshot) !== viewerKey(previousAuth)) accountChanged();
    else if ((event.kind === "auth_changed" && authAccessKey(event.authSnapshot) !== authAccessKey(previousAuth)) ||
        (event.kind === "data_invalidated" && event.changedScopes?.includes("identity"))) accessChanged();
    else if (invalidatesBrowse(event)) invalidateBrowse();
    for (const name of snapshotNames) {
      if (name in event) snapshots.set(name, event[name as keyof RuntimeEvent]);
    }
    for (const listener of [...listeners.values()]) {
      try { listener(event); }
      catch (error) { console.warn("Volt runtime listener failed", error); }
    }
  });
  let asyncInvocationQueue: Promise<unknown> = Promise.resolve();
  const pendingReads = new Map<string, { epoch: number; promise: Promise<unknown> }>();

  return new Proxy(runtime, {
    get(target, property, receiver) {
      if (property === "subscribe") return (listener: (event: RuntimeEvent) => void) => {
        const id = nextListenerId++;
        if (!disposed) listeners.set(id, listener);
        return id;
      };
      if (property === "unsubscribe") return (id: number) => { listeners.delete(id); };
      if (snapshots.has(String(property))) return () => snapshots.get(String(property));
      const value = Reflect.get(target, property, receiver);
      if (typeof value !== "function") return normalizeFromWasm(value);
      return function invoke(...args: unknown[]): Promise<unknown> {
        if (disposed) return Promise.resolve(undefined);
        if (property === "dispose") {
          disposed = true;
          listeners.clear();
          invalidateBrowse();
        }
        // Switching or creating accounts changes whose catalogue is cached.
        if (/^(signIn|signOut|lockProfile|bootstrapOwner|createAccount|refreshBrowserSession)/.test(String(property))) accountChanged();
        else if (/^(setUserItem|stopPlayback|reportPlaybackProgress)/.test(String(property))) invalidateBrowse();
        const epoch = cacheEpoch;
        const account = accountEpoch;
        let access = accessEpoch;
        const cacheKey = browseMethods.has(String(property)) ? JSON.stringify([property, args]) : null;
        const cached = cacheKey ? browseCache.get(cacheKey) : undefined;
        if (cached && cached.expires > Date.now()) {
          // Promote hot routes without extending their freshness window.
          browseCache.delete(cacheKey!); browseCache.set(cacheKey!, cached);
          return Promise.resolve(cached.value);
        }
        if (cached) browseCache.delete(cacheKey!);
        // Ingest can emit many invalidations while a catalogue request is slow.
        // Share an identical in-flight read instead of building a request backlog.
        const readKey = String(property).startsWith("load")
          ? JSON.stringify([property, args]) : null;
        const pending = readKey ? pendingReads.get(readKey) : undefined;
        if (pending) {
          if (pending.epoch === epoch) return pending.promise;
          // An ingest burst schedules at most one fresh read after the current one.
          return pending.promise.then(() => invoke(...args), () => invoke(...args));
        }
        const name = String(property);
        const run = (): Promise<unknown> | unknown => {
          // A queued browse must not run using another account's credentials.
          if (cacheKey && account !== accountEpoch) throw new DOMException("Account access changed", "AbortError");
          access = accessEpoch;
          if (SESSION_REFRESH_METHODS.has(name)) return withSessionRefreshLock(() => value.apply(target, args));
          const auth = snapshots.get("authSnapshot") as AuthSnapshot | undefined;
          if (!SESSION_EXEMPT_METHOD.test(name) && sessionNeedsRenewal(auth)) {
            return renewExpiringSession(target, auth).then(() => value.apply(target, args));
          }
          return value.apply(target, args);
        };
        const normalized = asyncInvocationQueue.then(async () => {
          let resolved = await run();
          // The answer may predate a permission change, so ask again. A busy server can keep
          // announcing changes; the page reloads on each one anyway, so stop after a few.
          for (let retry = 0; cacheKey && access !== accessEpoch && account === accountEpoch && !disposed && retry < 3; retry++) resolved = await run();
          if (cacheKey && account !== accountEpoch) throw new DOMException("Account access changed", "AbortError");
          const value = normalizeFromWasm(resolved);
          // An empty menu only means a new library is still being counted, so ask again next time.
          const uncounted = name === "loadDiscoveryNavigation" && isEmptyNavigation(value);
          if (cacheKey && epoch === cacheEpoch && !disposed && !uncounted) {
            if (browseCache.size >= 80) browseCache.delete(browseCache.keys().next().value!);
            browseCache.set(cacheKey, { value, expires: Date.now() + 30_000 });
          }
          return value;
        });
        asyncInvocationQueue = normalized.then(() => undefined, () => undefined);
        if (readKey) {
          pendingReads.set(readKey, { epoch, promise: normalized });
          const clear = () => { pendingReads.delete(readKey); };
          void normalized.then(clear, clear);
        }
        return normalized;
      };
    },
  }) as VoltRuntimeLike;
}

export async function createVoltRuntime(endpoint: string): Promise<VoltRuntimeLike> {
  const wasmModuleUrl = new URL("../../pkg/volt_client_wasm.js", import.meta.url).href;
  const module = (await import(
    /* @vite-ignore */ wasmModuleUrl
  )) as {
    default: (options?: { module_or_path?: string | URL }) => Promise<void>;
    VoltRuntime: new (
      endpoint: string,
      transport: BrowserTransportAdapter,
      storage: BrowserStorageAdapter,
      browser: BrowserPlaybackAdapter,
    ) => VoltRuntimeLike;
  };

  await module.default({ module_or_path: wasmBinaryUrl });
  return wrapWasmRuntime(
    new module.VoltRuntime(
      endpoint,
      new BrowserTransportAdapter(endpoint),
      new BrowserStorageAdapter(),
      new BrowserPlaybackAdapter(),
    ),
  );
}
