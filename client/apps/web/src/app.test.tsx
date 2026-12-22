import { episodePlayLabel } from "./episode-label";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App, ModernWatchRail } from "./app";

describe("timeline pointer geometry", () => {
  afterEach(() => {cleanup();vi.unstubAllGlobals();});
  it("tracks the mouse at different offsets without queuing seeks while dragging", async () => {
    vi.stubGlobal("PointerEvent",MouseEvent);
    let finish:()=>void=()=>{};
    const onCommit=vi.fn(()=>new Promise<void>(resolve=>{finish=resolve;}));
    const {container}=render(<ModernWatchRail bufferedPercent={20} chapters={[]} currentPositionMs={1000} maxPositionMs={100000} progressPercent={1} onCommit={onCommit}/>);
    const rail=container.querySelector(".watch-rail-shell")!;
    vi.spyOn(rail,"getBoundingClientRect").mockReturnValue({left:80,width:800,right:880,top:0,bottom:32,height:32,x:80,y:0,toJSON:()=>({})});
    const input=screen.getByRole("slider");
    input.setPointerCapture=vi.fn();input.releasePointerCapture=vi.fn();
    fireEvent.pointerDown(input,{clientX:160,button:0,pointerId:1});
    for(const [x,percent] of [[280,25],[480,50],[720,80]]) {
      fireEvent.pointerMove(input,{clientX:x,pointerId:1});
      expect(container.querySelector(".watch-rail-thumb")).toHaveStyle({left:`${percent}%`});
      expect(onCommit).not.toHaveBeenCalled();
    }
    fireEvent.pointerUp(input,{clientX:680,pointerId:1});
    expect(onCommit).toHaveBeenCalledExactlyOnceWith(75000);
    expect(container.querySelector(".watch-rail-thumb")).toHaveStyle({left:"75%"});
    await act(async()=>finish());
  });
  it("cancels a touch drag and commits keyboard changes once", async()=>{
    vi.stubGlobal("PointerEvent",MouseEvent);
    const onCommit=vi.fn(async()=>{});
    const {container}=render(<ModernWatchRail bufferedPercent={0} chapters={[]} currentPositionMs={1000} maxPositionMs={100000} progressPercent={1} onCommit={onCommit}/>);
    const input=screen.getByRole("slider"); input.setPointerCapture=vi.fn();
    fireEvent.pointerDown(input,{clientX:100,button:0,pointerId:1});fireEvent.pointerCancel(input,{pointerId:1});
    expect(onCommit).not.toHaveBeenCalled();expect(container.querySelector(".watch-rail-thumb")).toHaveStyle({left:"1%"});
    fireEvent.input(input,{target:{value:"50000"}});fireEvent.keyUp(input,{key:"ArrowRight"});
    await waitFor(()=>expect(onCommit).toHaveBeenCalledExactlyOnceWith(50000));
  });
});
import type {
  AuthSnapshot,
  ConnectionSnapshot,
  ContinueWatchingEntry,
  DeviceRegistration,
  OwnerBootstrapStatus,
  PlaybackAudioTrackOption,
  PlaybackBookmark,
  PlaybackControllerSnapshot,
  PlaybackDecision,
  PlaybackProfile,
  PlaybackSeekPayload,
  PlaybackStartPayload,
  PlaybackSubtitleTrackOption,
  PlayerHome,
  PlayerLibrary,
  PlayerLibraryPage,
  PlayerPlayable,
  PlayerNextUpEntry,
  PlayerSeasonDetail,
  PlayerShellSnapshot,
  PlayerTitleDetail,
  RuntimeEvent,
  UserItemData,
  VoltRuntimeLike,
} from "./runtime/module";

const { FakeHls } = vi.hoisted(() => {
  const listeners = new WeakMap<
    FakeHlsImpl,
    Map<string, Set<(...args: unknown[]) => void>>
  >();

  class FakeHlsImpl {
    static Events = {
      MANIFEST_PARSED: "manifestParsed",
      FRAG_BUFFERED: "fragBuffered",
      ERROR: "error",
    } as const;

    static ErrorTypes = {
      MEDIA_ERROR: "mediaError",
      NETWORK_ERROR: "networkError",
    } as const;

    static isSupported = vi.fn(() => true);
    static lastLoadedSource: string | null = null;
    static loadSourceCallCount = 0;

    constructor(_config?: unknown) {
      listeners.set(this, new Map());
    }

    loadSource(source: string): void {
      FakeHlsImpl.lastLoadedSource = source;
      FakeHlsImpl.loadSourceCallCount += 1;
    }

    attachMedia(_media: HTMLMediaElement): void {
      queueMicrotask(() => {
        this.emit(FakeHlsImpl.Events.MANIFEST_PARSED);
      });
    }

    on(event: string, handler: (...args: unknown[]) => void): void {
      const eventListeners = listeners.get(this);
      if (!eventListeners) {
        return;
      }
      const handlers = eventListeners.get(event) ?? new Set();
      handlers.add(handler);
      eventListeners.set(event, handlers);
    }

    destroy(): void {
      listeners.delete(this);
    }

    recoverMediaError(): void {}

    swapAudioCodec(): void {}

    private emit(event: string, ...args: unknown[]): void {
      const eventListeners = listeners.get(this)?.get(event);
      if (!eventListeners) {
        return;
      }
      for (const listener of eventListeners) {
        listener(...args);
      }
    }
  }

  return { FakeHls: FakeHlsImpl };
});

vi.mock("hls.js", async (importOriginal) => {
  const { default: Hls } = await importOriginal<typeof import("hls.js")>();
  return { default: Object.assign(FakeHls, { DefaultConfig: Hls.DefaultConfig }) };
});

const DEFAULT_CONNECTION: ConnectionSnapshot = {
  state: "signed_out",
  last_error: null,
  invalidated_scopes: [],
};

const DEFAULT_PLAYER: PlayerShellSnapshot = {
  state: "unauthenticated",
};

const DEFAULT_PLAYBACK_CONTROLLER: PlaybackControllerSnapshot = {
  playable: null,
  decision: null,
  playback: null,
  attachStrategy: null,
  phase: "idle",
  paused: true,
  logicalPositionMs: 0,
  logicalRuntimeMs: null,
  scrubPreviewPositionMs: null,
  pendingDirectSeekPositionMs: null,
  bufferedRanges: [],
  playbackRate: 1,
  selectedAudioTrackIndex: null,
  selectedSubtitleTrackIndex: null,
  currentChapterIndex: null,
  error: null,
  seekAlignment: null,
  playbackActionRequired: false,
  chromeVisible: true,
  chromePinned: false,
  nextUpEntry: null,
  autoplayNextEnabled: true,
  autoplayNextCanceled: false,
  nextUpVisible: false,
  nextUpCountdownMs: null,
  playbackGeneration: 0,
  mediaMountVersion: 0,
  desiredMediaTimeMs: null,
  pendingClientOffsetMs: null,
};

const MOVIES_LIBRARY: PlayerLibrary = {
  id: "library-movies",
  name: "Films",
  slug: "films",
  kind: "MOVIES",
};

const SERIES_LIBRARY: PlayerLibrary = {
  id: "library-series",
  name: "Shows",
  slug: "shows",
  kind: "SERIES",
};

const ARRIVAL_BOOKMARK: PlaybackBookmark = {
  itemKind: "MOVIE",
  itemId: "movie-1",
  positionMs: 420_000,
  runtimeMs: 6_960_000,
  updatedAtMs: 1_700_000_000_000,
  resumable: true,
};

const WHEEL_OF_FIRE_BOOKMARK: PlaybackBookmark = {
  itemKind: "EPISODE",
  itemId: "episode-1",
  positionMs: 120_000,
  runtimeMs: 3_600_000,
  updatedAtMs: 1_700_000_100_000,
  resumable: true,
};

const ARRIVAL_CONTINUE: ContinueWatchingEntry = {
  playableRef: "movie:movie-1",
  itemKind: "MOVIE",
  itemId: "movie-1",
  libraryId: MOVIES_LIBRARY.id,
  librarySlug: MOVIES_LIBRARY.slug,
  titleSlug: "arrival",
  seasonSlug: null,
  title: "Arrival",
  playableTitle: "Arrival",
  subtitle: "2016",
  posterUrl: null,
  userData: null,
  positionMs: ARRIVAL_BOOKMARK.positionMs,
  runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
  updatedAtMs: ARRIVAL_BOOKMARK.updatedAtMs,
  resumable: true,
};

const EPISODE_CONTINUE: ContinueWatchingEntry = {
  playableRef: "episode:episode-1",
  itemKind: "EPISODE",
  itemId: "episode-1",
  libraryId: SERIES_LIBRARY.id,
  librarySlug: SERIES_LIBRARY.slug,
  titleSlug: "station-eleven",
  seasonSlug: "season-1",
  title: "Station Eleven",
  playableTitle: "Wheel of Fire",
  subtitle: "Season 1 · Episode 1",
  posterUrl: null,
  userData: null,
  positionMs: WHEEL_OF_FIRE_BOOKMARK.positionMs,
  runtimeMs: WHEEL_OF_FIRE_BOOKMARK.runtimeMs,
  updatedAtMs: WHEEL_OF_FIRE_BOOKMARK.updatedAtMs,
  resumable: true,
};

const NEXT_UP_ENTRY = {
  playableRef: "episode:episode-2",
  itemKind: "EPISODE",
  itemId: "episode-2",
  libraryId: SERIES_LIBRARY.id,
  librarySlug: SERIES_LIBRARY.slug,
  titleSlug: "station-eleven",
  seasonSlug: "season-1",
  title: "Station Eleven",
  playableTitle: "Hawk from a Handsaw",
  subtitle: "Episode 2",
  posterUrl: null,
  userData: null,
  runtimeMs: 3_600_000,
} as const;

function signedOutAuth(): AuthSnapshot {
  return {
    is_authenticated: false,
    viewer: null,
    access: { global: [], libraries: [], devices: [], sessions: [] },
    session: null,
    access_token: null,
    access_token_expires_at_ms: null,
  };
}

function authenticatedAuth(input?: {
  role?: "admin" | "operator" | "user";
  global?: string[];
}): AuthSnapshot {
  const role = input?.role ?? "admin";
  const global =
    input?.global ??
    (role === "admin"
      ? ["users_manage", "library_admin", "operations_read"]
      : []);

  return {
    is_authenticated: true,
    viewer: {
      profile: {
        id: "user-1",
        username: "owner",
        display_name: "Owner",
        role,
        disabled: false,
      },
      policy: {
        remote_access_allowed: true,
        playback_allowed: true,
        download_allowed: true,
        transcoding_allowed: true,
        max_active_sessions: null,
      },
    },
    access: {
      global,
      libraries: [],
      devices: [],
      sessions: [],
    },
    session: {
      id: "session-1",
      user_id: "user-1",
      device_id: "device-1",
      authentication_method: "local_password",
      last_seen_at: 123,
      revoked: false,
    },
    access_token: "access-token",
    access_token_expires_at_ms: 999_999,
  };
}

function emptyAudioTracks(): PlaybackAudioTrackOption[] {
  return [];
}

function emptySubtitleTracks(): PlaybackSubtitleTrackOption[] {
  return [];
}

class MockRuntime implements VoltRuntimeLike {
  loadPlayerLibraryTitles = vi.fn(async () => ({ playerLibraryTitles: [] }));
  loadPlayerSearch = vi.fn(async () => ({ playerSearch: { totalCount: 0, libraries: [] } }));
  loadSavedLists = vi.fn(async () => ({ collections: [], playlists: [] }));
  loadDiscoveryNavigation = vi.fn(async () => ({discoveryNavigation:{movies:1,shows:1,anime:0}}));
  loadDiscoveryHome = vi.fn<(...args: unknown[]) => Promise<unknown>>(async () => ({discoveryHome:{shelves:[]}}));
  loadDiscoveryCatalog = vi.fn(async () => ({discoveryCatalog:{page:{requestId:"catalog",modelVersion:"test",surface:"for_you",label:"All Titles",confidence:0,items:[]},hasMore:false}}));

  loadRecommendations = vi.fn(async (_input?: Record<string, unknown>) => ({ recommendations: { requestId: "test", surface: "for_you", label: "For You", items: [] as Array<{ itemRef: string; title: string; kind: string; reasons: string[] }> } }));
  async recordRecommendationInteractions() { return {}; }
  async loadRecommendationInsights() { return {}; }
  loadRecommendationTarget = vi.fn(async (_itemRef?: string) => ({ recommendationTarget: { librarySlug: "films", titleSlug: "arrival" } }));
  private listeners = new Map<number, (event: RuntimeEvent) => void>();
  private nextListenerId = 1;
  private auth = signedOutAuth();
  private connection = { ...DEFAULT_CONNECTION };
  private player = { ...DEFAULT_PLAYER };
  private playbackController = { ...DEFAULT_PLAYBACK_CONTROLLER };

  private nextPlaybackGeneration(remount = false): Pick<
    PlaybackControllerSnapshot,
    "playbackGeneration" | "mediaMountVersion"
  > {
    return {
      playbackGeneration: this.playbackController.playbackGeneration + 1,
      mediaMountVersion:
        this.playbackController.mediaMountVersion + (remount ? 1 : 0),
    };
  }

  ownerBootstrapStatus: OwnerBootstrapStatus = { allowed: false };
  authProviders = ["LOCAL_PASSWORD"];

  playerLibraries = [MOVIES_LIBRARY, SERIES_LIBRARY];

  playerHome: PlayerHome = {
    libraries: this.playerLibraries,
    continueWatching: [ARRIVAL_CONTINUE, EPISODE_CONTINUE],
    nextUp: [NEXT_UP_ENTRY],
    recentRails: [
      {
        library: MOVIES_LIBRARY,
        items: [
          {
            titleRef: "movie:movie-1",
            titleId: "movie-1",
            kind: "MOVIE",
            title: "Arrival",
            titleSlug: "arrival",
            playableRef: "movie:movie-1",
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            bookmark: ARRIVAL_BOOKMARK,
            resumeEntry: ARRIVAL_CONTINUE,
            nextUpEntry: null,
            summary: "First contact changes everything.",
            subtitle: "2016",
            posterUrl: null,
            userData: null,
          },
        ],
      },
      {
        library: SERIES_LIBRARY,
        items: [
          {
            titleRef: "series:series-1",
            titleId: "series-1",
            kind: "SERIES",
            title: "Station Eleven",
            titleSlug: "station-eleven",
            playableRef: null,
            runtimeMs: null,
            bookmark: null,
            resumeEntry: EPISODE_CONTINUE,
            nextUpEntry: NEXT_UP_ENTRY,
            summary: "Survivors create something gentler.",
            subtitle: "1 season",
            posterUrl: null,
            userData: null,
          },
        ],
      },
    ],
  };

  playerLibrariesBySlug: Record<string, PlayerLibraryPage> = {
    films: {
      library: MOVIES_LIBRARY,
      totalCount: 1,
      items: [
        {
          titleRef: "movie:movie-1",
          titleId: "movie-1",
          kind: "MOVIE",
          title: "Arrival",
          titleSlug: "arrival",
          playableRef: "movie:movie-1",
          runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
          bookmark: ARRIVAL_BOOKMARK,
          resumeEntry: ARRIVAL_CONTINUE,
          nextUpEntry: null,
          summary: "First contact changes everything.",
          subtitle: "2016",
          posterUrl: null,
          userData: null,
        },
      ],
    },
    shows: {
      library: SERIES_LIBRARY,
      totalCount: 1,
      items: [
        {
          titleRef: "series:series-1",
          titleId: "series-1",
          kind: "SERIES",
          title: "Station Eleven",
          titleSlug: "station-eleven",
          playableRef: null,
          runtimeMs: null,
          bookmark: null,
          resumeEntry: EPISODE_CONTINUE,
          nextUpEntry: NEXT_UP_ENTRY,
          summary: "Survivors create something gentler.",
          subtitle: "1 season",
          posterUrl: null,
          userData: null,
        },
      ],
    },
  };

  playerTitles: Record<string, PlayerTitleDetail> = {
    "films/arrival": {
      library: MOVIES_LIBRARY,
      titleRef: "movie:movie-1",
      titleId: "movie-1",
      kind: "MOVIE",
      title: "Arrival",
      titleSlug: "arrival",
      summary: "First contact changes everything.",
      subtitle: "2016",
      posterUrl: null,
      userData: null,
      metadataComplete: true,
      playableRef: "movie:movie-1",
      bookmark: ARRIVAL_BOOKMARK,
      resumeEntry: ARRIVAL_CONTINUE,
      nextUpEntry: null,
      seasons: [],
    },
    "shows/station-eleven": {
      library: SERIES_LIBRARY,
      titleRef: "series:series-1",
      titleId: "series-1",
      kind: "SERIES",
      title: "Station Eleven",
      titleSlug: "station-eleven",
      summary: "Survivors create something gentler.",
      subtitle: "1 season",
      posterUrl: null,
      userData: null,
      metadataComplete: true,
      playableRef: null,
      bookmark: null,
      resumeEntry: EPISODE_CONTINUE,
      nextUpEntry: NEXT_UP_ENTRY,
      seasons: [
        {
          seasonId: "season-1",
          seasonSlug: "season-1",
          seasonNumber: 1,
          title: "Season 1",
          episodeCount: 2,
        },
      ],
    },
  };

  playerSeasons: Record<string, PlayerSeasonDetail> = {
    "shows/station-eleven/season-1": {
      library: SERIES_LIBRARY,
      titleRef: "series:series-1",
      titleId: "series-1",
      title: "Station Eleven",
      titleSlug: "station-eleven",
      summary: "Season one introduces the Symphony.",
      posterUrl: null,
      seasonId: "season-1",
      seasonSlug: "season-1",
      seasonNumber: 1,
      seasonTitle: "Season 1",
      resumeEntry: EPISODE_CONTINUE,
      nextUpEntry: NEXT_UP_ENTRY,
      episodes: [
        {
          episodeId: "episode-1",
          playableRef: "episode:episode-1",
          title: "Wheel of Fire",
          episodeNumber: 1,
          summary: "The Symphony rolls into a changed world.",
          runtimeMs: 3_600_000,
          bookmark: WHEEL_OF_FIRE_BOOKMARK,
          userData: null,
        },
        {
          episodeId: "episode-2",
          playableRef: "episode:episode-2",
          title: "Hawk from a Handsaw",
          episodeNumber: 2,
          summary: "The Symphony rolls forward.",
          runtimeMs: 3_600_000,
          bookmark: null,
          userData: null,
        },
      ],
    },
  };

  playables: Record<string, PlayerPlayable> = {
    "movie:movie-1": {
      playableRef: "movie:movie-1",
      itemKind: "MOVIE",
      itemId: "movie-1",
      mediaId: "movie-1",
      library: MOVIES_LIBRARY,
      titleRef: "movie:movie-1",
      titleId: "movie-1",
      title: "Arrival",
      titleSlug: "arrival",
      seasonSlug: null,
      displayTitle: "Arrival",
      subtitle: "2016",
      summary: "First contact changes everything.",
      posterUrl: null,
      userData: null,
      bookmark: ARRIVAL_BOOKMARK,
      runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
      chapters: [
        { title: "Arrival", startPositionMs: 0, endPositionMs: 1_800_000 },
        { title: "First Contact", startPositionMs: 1_800_000, endPositionMs: 3_600_000 },
      ],
      nextUpEntry: null,
      previousPlayable: null,
      nextPlayable: null,
      previousPlayableRef: null,
      nextPlayableRef: null,
    },
    "episode:episode-1": {
      playableRef: "episode:episode-1",
      itemKind: "EPISODE",
      itemId: "episode-1",
      mediaId: "episode-1",
      library: SERIES_LIBRARY,
      titleRef: "series:series-1",
      titleId: "series-1",
      title: "Station Eleven",
      titleSlug: "station-eleven",
      seasonSlug: "season-1",
      displayTitle: "Wheel of Fire",
      subtitle: "Season 1 · Episode 1",
      summary: "The Symphony rolls into a changed world.",
      posterUrl: null,
      userData: null,
      bookmark: WHEEL_OF_FIRE_BOOKMARK,
      runtimeMs: WHEEL_OF_FIRE_BOOKMARK.runtimeMs,
      chapters: [
        { title: "Roadside", startPositionMs: 0, endPositionMs: 900_000 },
        { title: "Symphony", startPositionMs: 900_000, endPositionMs: 1_800_000 },
      ],
      nextUpEntry: NEXT_UP_ENTRY,
      previousPlayable: null,
      nextPlayable: {
        playableRef: "episode:episode-2",
        itemKind: "EPISODE",
        itemId: "episode-2",
      },
      previousPlayableRef: null,
      nextPlayableRef: "episode:episode-2",
    },
    "episode:episode-2": {
      playableRef: "episode:episode-2",
      itemKind: "EPISODE",
      itemId: "episode-2",
      mediaId: "episode-2",
      library: SERIES_LIBRARY,
      titleRef: "series:series-1",
      titleId: "series-1",
      title: "Station Eleven",
      titleSlug: "station-eleven",
      seasonSlug: "season-1",
      displayTitle: "Hawk from a Handsaw",
      subtitle: "Season 1 · Episode 2",
      summary: "The Symphony rolls forward.",
      posterUrl: null,
      userData: null,
      bookmark: null,
      runtimeMs: 3_600_000,
      chapters: [],
      nextUpEntry: null,
      previousPlayable: {
        playableRef: "episode:episode-1",
        itemKind: "EPISODE",
        itemId: "episode-1",
      },
      nextPlayable: null,
      previousPlayableRef: "episode:episode-1",
      nextPlayableRef: null,
    },
  };
  userItemData: Record<string, UserItemData> = {};

  private defaultUserItemData(itemRef: string): UserItemData {
    const [kind = "movie", itemId = itemRef] = itemRef.split(":", 2);
    const itemKind =
      kind === "series" ? "SERIES" : kind === "episode" ? "EPISODE" : "MOVIE";
    return {
      itemRef,
      itemKind,
      itemId,
      isFavorite: false,
      played: false,
      playCount: 0,
      lastPlayedAtMs: null,
      updatedAtMs: 0,
    };
  }

  private itemRefForPlayable(playableRef: string): string {
    const playable = this.playables[playableRef];
    if (!playable) {
      return playableRef;
    }
    const itemKind =
      playable.itemKind === "EPISODE" ? "episode" : "movie";
    return `${itemKind}:${playable.itemId}`;
  }

  setUserDisplayName = vi.fn(async () => ({}));
  setUserRole = vi.fn(async () => ({}));
  setUserDisabled = vi.fn(async () => ({}));
  setUserPolicy = vi.fn(async () => ({}));
  changeMyPassword = vi.fn(async () => ({}));
  setUserPassword = vi.fn(async () => true);
  revokeUserSessions = vi.fn(async () => 0);
  rotateJwtSigningKey = vi.fn(async () => true);
  addLibraryRoot = vi.fn(async () => ({}));
  scanLibraryRoot = vi.fn(async () => ({}));
  probePendingLibrarySources = vi.fn(async () => ({}));
  resolvePendingLibraryMetadata = vi.fn(async () => ({}));
  derivePendingSubtitleArtifacts = vi.fn(async () => ({}));
  derivePendingSeekArtifacts = vi.fn(async () => ({}));
  derivePendingTrickplayArtifacts = vi.fn(async () => ({}));
  loadSeekArtifactCounts = vi.fn(async () => ({ seekArtifactCounts: null }));
  loadUsers = vi.fn(async () => ({ users: [] }));
  loadUser = vi.fn(async () => ({ user: null }));
  loadActivePlaybackSessions = vi.fn(async () => ({ activePlaybackSessions: [] }));
  loadActivePlaybackSessionsForPlayable = vi.fn(async () => ({ activePlaybackSessionsForPlayable: [] }));
  loadPlaybackSession = vi.fn(async () => ({ playbackSession: null }));
  loadEventLogStats = vi.fn(async () => ({ eventLogStats: null }));
  loadSessions = vi.fn(async () => ({ sessions: [] }));
  loadViewer = vi.fn(async () => ({
    viewer: this.auth.viewer,
    session: this.auth.session,
  }));
  loadLibraryRoots = vi.fn(async () => ({ libraryRoots: [] }));
  loadLibraryIngestCandidates = vi.fn(async () => ({
    libraryIngestCandidates: { nodes: [], totalCount: 0 },
  }));
  loadEventHistory = vi.fn(async () => ({ eventHistory: [] }));
  loadLibraryEventHistory = vi.fn(async () => ({ libraryEventHistory: [] }));
  loadArtifactEventHistory = vi.fn(async () => ({ artifactEventHistory: [] }));
  loadPrimaryArtworkEventHistory = vi.fn(async () => ({
    primaryArtworkEventHistory: [],
  }));
  loadCollectionEventHistory = vi.fn(async () => ({ collectionEventHistory: [] }));
  loadDeviceEventHistory = vi.fn(async () => ({ deviceEventHistory: [] }));
  loadSessionEventHistory = vi.fn(async () => ({ sessionEventHistory: [] }));
  loadJobEventHistory = vi.fn(async () => ({ jobEventHistory: [] }));
  loadOperationsEventHistory = vi.fn(async () => ({
    operationsEventHistory: [],
  }));
  loadDisplayPreferencesEventHistory = vi.fn(async () => ({
    displayPreferencesEventHistory: [],
  }));
  loadUserItemDataEventHistory = vi.fn(async () => ({
    userItemDataEventHistory: [],
  }));
  loadPlaylistEventHistory = vi.fn(async () => ({ playlistEventHistory: [] }));
  loadPlaybackEventHistory = vi.fn(async () => ({ playbackEventHistory: [] }));
  loadPlaybackBookmarkEventHistory = vi.fn(async () => ({
    playbackBookmarkEventHistory: [],
  }));
  loadMovies = vi.fn(async () => ({ movies: { nodes: [], totalCount: 0 } }));
  loadMovie = vi.fn(async () => ({ movie: null }));
  loadSeriesList = vi.fn(async () => ({ seriesList: { nodes: [], totalCount: 0 } }));
  loadSeriesDetail = vi.fn(async () => ({ seriesDetail: null }));
  loadPlaybackBookmark = vi.fn(async (mediaId: string) => ({
    playbackBookmark:
      mediaId === "movie-1"
        ? ARRIVAL_BOOKMARK
        : mediaId === "episode-1"
          ? WHEEL_OF_FIRE_BOOKMARK
          : null,
  }));
  loadAuditLog = vi.fn(async () => ({ auditLog: { nodes: [], totalCount: 0 } }));
  loadOperationsDashboard = vi.fn(async () => ({ operationsDashboard: null }));
  loadResourceHistory = vi.fn(async () => ({ resourceHistory: null }));
  loadRequestHistory = vi.fn(async () => ({ requestHistory: null }));

  loadAuthProviders = vi.fn(async () => ({ authProviders: this.authProviders }));
  loadOwnerBootstrapStatus = vi.fn(async () => ({
    ownerBootstrapStatus: this.ownerBootstrapStatus,
  }));

  loadPlayerLibraries = vi.fn(async () => ({
    playerLibraries: this.playerLibraries,
  }));
  loadPlayerHome = vi.fn(async () => ({ playerHome: this.playerHome }));
  loadPlayerLibrary = vi.fn(async (librarySlug: string) => ({
    playerLibrary: this.playerLibrariesBySlug[librarySlug] ?? null,
  }));
  prepareTrailer = vi.fn(async (_itemRef: string) => ({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}}));
  loadPlayerTitle = vi.fn(async (librarySlug: string, titleSlug: string) => ({
    playerTitle: this.playerTitles[`${librarySlug}/${titleSlug}`] ?? null,
  }));
  loadPlayerSeason = vi.fn(
    async (librarySlug: string, titleSlug: string, seasonSlug: string) => ({
      playerSeason: this.playerSeasons[`${librarySlug}/${titleSlug}/${seasonSlug}`] ?? null,
    }),
  );
  loadPlayableForWatch = vi.fn(async (playableRef: string) => ({
    playableForWatch: this.playables[playableRef] ?? null,
  }));
  loadUserItemData = vi.fn(async (itemRef: string) => ({
    userItemData: this.userItemData[itemRef] ?? this.defaultUserItemData(itemRef),
  }));
  loadUserItemDataForPlayable = vi.fn(async (playableRef: string) => {
    const itemRef = this.itemRefForPlayable(playableRef);
    return {
      userItemDataForPlayable:
        this.userItemData[itemRef] ?? this.defaultUserItemData(itemRef),
    };
  });
  setUserItemFavorite = vi.fn(async (itemRef: string, isFavorite: boolean) => {
    const current = this.userItemData[itemRef] ?? this.defaultUserItemData(itemRef);
    const next = {
      ...current,
      isFavorite,
      updatedAtMs: Date.now(),
    };
    this.userItemData[itemRef] = next;
    return { setUserItemFavorite: next };
  });
  setUserItemFavoriteForPlayable = vi.fn(
    async (playableRef: string, isFavorite: boolean) => {
      const itemRef = this.itemRefForPlayable(playableRef);
      const { setUserItemFavorite } = await this.setUserItemFavorite(itemRef, isFavorite);
      return { setUserItemFavoriteForPlayable: setUserItemFavorite };
    },
  );
  setUserItemPlayed = vi.fn(
    async (itemRef: string, played: boolean, lastPlayedAtMs?: number | null) => {
      const current = this.userItemData[itemRef] ?? this.defaultUserItemData(itemRef);
      const next = {
        ...current,
        played,
        playCount: played ? Math.max(1, current.playCount) : 0,
        lastPlayedAtMs: played ? (lastPlayedAtMs ?? Date.now()) : null,
        updatedAtMs: Date.now(),
      };
      this.userItemData[itemRef] = next;
      return { setUserItemPlayed: next };
    },
  );
  setUserItemsPlayed = vi.fn(async (itemRefs: string[], played: boolean) => {
    for (const itemRef of itemRefs) await this.setUserItemPlayed(itemRef, played, null);
    return { setUserItemsPlayed: [] };
  });

  setUserItemPlayedForPlayable = vi.fn(
    async (playableRef: string, played: boolean, lastPlayedAtMs?: number | null) => {
      const itemRef = this.itemRefForPlayable(playableRef);
      const { setUserItemPlayed } = await this.setUserItemPlayed(
        itemRef,
        played,
        lastPlayedAtMs,
      );
      return { setUserItemPlayedForPlayable: setUserItemPlayed };
    },
  );
  setUserItemRating = vi.fn(async (itemRef: string, personalRating?: number | null) => {
    const current = this.userItemData[itemRef] ?? this.defaultUserItemData(itemRef);
    const next = {
      ...current,
      personalRating: personalRating ?? null,
      updatedAtMs: Date.now(),
    };
    this.userItemData[itemRef] = next;
    return { setUserItemRating: next };
  });
  setUserItemRatingForPlayable = vi.fn(
    async (playableRef: string, personalRating?: number | null) => {
      const itemRef = this.itemRefForPlayable(playableRef);
      const { setUserItemRating } = await this.setUserItemRating(itemRef, personalRating);
      return { setUserItemRatingForPlayable: setUserItemRating };
    },
  );

  loadWatch = vi.fn(async (playableRef: string, startMode: "resume" | "beginning") => {
    const playable = this.playables[playableRef] ?? null;
    if (!playable) {
      throw new Error("playable not found");
    }
    const decisionData = (await this.playbackDecision({
      mediaId: playable.mediaId,
      playbackProfile: this.detectPlaybackProfile(),
      selectedAudioTrackIndex: this.playbackController.selectedAudioTrackIndex,
      selectedSubtitleTrackIndex: this.playbackController.selectedSubtitleTrackIndex,
    })) as { playbackDecision?: PlaybackDecision };
    const decision = decisionData.playbackDecision ?? null;
    const startPositionMs =
      startMode === "beginning"
        ? 0
        : playable.bookmark?.resumable
          ? playable.bookmark.positionMs
          : 0;
    const startData = (await this.startPlayback({
      decisionId: decision?.id ?? `decision:${playable.mediaId}`,
      startPositionMs,
    })) as { startPlayback?: PlaybackStartPayload };
    const playback = startData.startPlayback ?? null;
    this.playbackController = {
      ...DEFAULT_PLAYBACK_CONTROLLER,
      playable,
      decision,
      playback,
      attachStrategy:
        playback?.session.selectedMethod === "DIRECT_FILE" ? "direct_file" : "hls_js",
      phase: startPositionMs > 0 ? "recovering" : "starting",
      paused: false,
      logicalPositionMs: playback?.lease.requestedPositionMs ?? startPositionMs,
      logicalRuntimeMs: playback?.session.runtimeMs ?? playable.runtimeMs,
      selectedAudioTrackIndex: playback?.session.selectedAudioTrackIndex ?? null,
      selectedSubtitleTrackIndex: playback?.session.selectedSubtitleTrackIndex ?? null,
      currentChapterIndex: playable.chapters.length > 0 ? 0 : null,
      playbackRate: this.playbackController.playbackRate,
      nextUpEntry: playable.nextUpEntry,
      autoplayNextEnabled: this.playbackController.autoplayNextEnabled,
      nextUpVisible: this.shouldShowNextUp(playable.nextUpEntry, playback?.session.runtimeMs ?? playable.runtimeMs, startPositionMs),
      desiredMediaTimeMs: startPositionMs,
      pendingClientOffsetMs:
        playback && playback.clientStartOffsetMs > 0 ? playback.clientStartOffsetMs : null,
      ...this.nextPlaybackGeneration(true),
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  togglePause = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      paused: !this.playbackController.paused,
      phase: this.playbackController.paused ? "playing" : "paused",
    };
    this.emit("playback_controller_changed");
  });

  beginScrub = vi.fn((positionMs: number) => {
    this.playbackController = {
      ...this.playbackController,
      scrubPreviewPositionMs: positionMs,
      chromeVisible: true,
    };
    this.emit("playback_controller_changed");
  });

  updateScrub = vi.fn((positionMs: number) => {
    this.playbackController = {
      ...this.playbackController,
      scrubPreviewPositionMs: positionMs,
    };
    this.emit("playback_controller_changed");
  });

  commitScrub = vi.fn(async () => {
    if (this.playbackController.scrubPreviewPositionMs !== null) {
      await this.seekTo(this.playbackController.scrubPreviewPositionMs);
    }
    return this.playbackController;
  });

  cancelScrub = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      scrubPreviewPositionMs: null,
    };
    this.emit("playback_controller_changed");
  });

  seekTo = vi.fn(async (positionMs: number) => {
    if (!this.playbackController.playback) {
      return this.playbackController;
    }
    if (this.playbackController.playback.session.selectedMethod === "DIRECT_FILE") {
      this.playbackController = {
        ...this.playbackController,
        pendingDirectSeekPositionMs: positionMs,
        scrubPreviewPositionMs: null,
        logicalPositionMs: positionMs,
        phase: "seeking",
        autoplayNextCanceled: this.shouldShowNextUp(this.playbackController.nextUpEntry, this.playbackController.logicalRuntimeMs, positionMs)
          ? this.playbackController.autoplayNextCanceled
          : false,
        nextUpVisible: this.shouldShowNextUp(
          this.playbackController.nextUpEntry,
          this.playbackController.logicalRuntimeMs,
          positionMs,
        ),
        nextUpCountdownMs: null,
        desiredMediaTimeMs: positionMs,
        ...this.nextPlaybackGeneration(false),
      };
      this.emit("playback_controller_changed");
      return this.playbackController;
    }
    const data = (await this.seekPlaybackSession({
      playbackSessionId: this.playbackController.playback.session.id,
      positionMs,
    })) as { seekPlaybackSession?: PlaybackSeekPayload };
    const playback = data.seekPlaybackSession
      ? ({
          ...data.seekPlaybackSession,
        } satisfies PlaybackStartPayload)
      : null;
    this.playbackController = {
      ...this.playbackController,
      playback,
      phase: "seeking",
      paused: false,
      logicalPositionMs: positionMs,
      scrubPreviewPositionMs: null,
      seekAlignment: data.seekPlaybackSession?.seekAlignment ?? null,
      autoplayNextCanceled: this.shouldShowNextUp(this.playbackController.nextUpEntry, this.playbackController.logicalRuntimeMs, positionMs)
        ? this.playbackController.autoplayNextCanceled
        : false,
      nextUpVisible: this.shouldShowNextUp(
        this.playbackController.nextUpEntry,
        this.playbackController.logicalRuntimeMs,
        positionMs,
      ),
      nextUpCountdownMs: null,
      desiredMediaTimeMs:
        data.seekPlaybackSession?.clientStartOffsetMs && data.seekPlaybackSession.clientStartOffsetMs > 0
          ? data.seekPlaybackSession.clientStartOffsetMs
          : null,
      pendingClientOffsetMs:
        data.seekPlaybackSession?.clientStartOffsetMs && data.seekPlaybackSession.clientStartOffsetMs > 0
          ? data.seekPlaybackSession.clientStartOffsetMs
          : null,
      ...this.nextPlaybackGeneration(true),
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  seekRelative = vi.fn(async (deltaMs: number) => {
    const basePositionMs =
      this.playbackController.scrubPreviewPositionMs ?? this.playbackController.logicalPositionMs;
    return await this.seekTo(Math.max(0, basePositionMs + deltaMs));
  });

  seekToChapter = vi.fn(async (chapterIndex: number) => {
    const chapter = this.playbackController.playable?.chapters[chapterIndex];
    if (!chapter) {
      return this.playbackController;
    }
    return await this.seekTo(chapter.startPositionMs);
  });

  setPlaybackQuality = vi.fn(async (quality: string) => {
    this.setPlaybackControllerState({ qualityPreference: quality });
    return this.playbackController;
  });

  setPlaybackRate = vi.fn(async (rate: number) => {
    this.playbackController = {
      ...this.playbackController,
      playbackRate: rate,
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  setAutoplayNextEnabled = vi.fn(async (enabled: boolean) => {
    this.playbackController = {
      ...this.playbackController,
      autoplayNextEnabled: enabled,
      nextUpCountdownMs:
        enabled &&
        !this.playbackController.autoplayNextCanceled &&
        this.playbackController.nextUpVisible &&
        this.playbackController.paused
          ? 5_000
          : null,
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  dismissNextUpForCurrentPlayable = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      autoplayNextCanceled: true,
      nextUpCountdownMs: null,
      nextUpVisible: this.playbackController.nextUpEntry !== null,
    };
    this.emit("playback_controller_changed");
  });

  loadSavedList = vi.fn(async (..._request: unknown[]): Promise<any> => ({ playlist: null }));

  setQueuedNext = vi.fn((_playableRef: string, entry: PlayerNextUpEntry | null) => {
    this.playbackController = { ...this.playbackController, nextUpEntry: entry };
    this.emit("playback_controller_changed");
  });

  clearQueuedNext = vi.fn();

  playNextPlayable = vi.fn(async () => {
    const nextPlayableRef = this.playbackController.nextUpEntry?.playableRef;
    if (!nextPlayableRef) {
      return this.playbackController;
    }
    return await this.loadWatch(nextPlayableRef, "beginning");
  });

  setAudioTrack = vi.fn(async (trackIndex?: number | null) => {
    this.playbackController = {
      ...this.playbackController,
      selectedAudioTrackIndex: trackIndex ?? null,
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  setSubtitleTrack = vi.fn(async (trackIndex?: number | null) => {
    this.playbackController = {
      ...this.playbackController,
      selectedSubtitleTrackIndex: trackIndex ?? null,
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  showChrome = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      chromeVisible: true,
    };
    this.emit("playback_controller_changed");
  });

  hideChrome = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      chromeVisible: false,
    };
    this.emit("playback_controller_changed");
  });

  setChromePinned = vi.fn((pinned: boolean) => {
    this.playbackController = {
      ...this.playbackController,
      chromePinned: pinned,
      chromeVisible: pinned ? true : this.playbackController.chromeVisible,
    };
    this.emit("playback_controller_changed");
  });

  stopPlayback = vi.fn(async () => {
    if (this.playbackController.playback) {
      await this.endPlaybackSession({
        playbackSessionId: this.playbackController.playback.session.id,
        positionMs: this.playbackController.logicalPositionMs,
      });
    }
    this.playbackController = {
      ...this.playbackController,
      playback: null,
      phase: "stopped",
      paused: true,
      pendingDirectSeekPositionMs: null,
      scrubPreviewPositionMs: null,
      autoplayNextCanceled: false,
      nextUpVisible: false,
      nextUpCountdownMs: null,
      desiredMediaTimeMs: null,
      pendingClientOffsetMs: null,
      ...this.nextPlaybackGeneration(true),
    };
    this.emit("playback_controller_changed");
    return this.playbackController;
  });

  bridgeMediaMounted = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      error: null,
      chromeVisible: true,
    };
    this.emit("playback_controller_changed");
  });

  bridgeManifestParsed = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      phase:
        this.playbackController.phase === "starting" ||
        this.playbackController.phase === "seeking"
          ? "recovering"
          : this.playbackController.phase,
      error: null,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackStarted = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      paused: false,
      phase: "playing",
      playbackActionRequired: false,
      error: null,
      desiredMediaTimeMs: null,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackPaused = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      paused: true,
      phase: "paused",
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackActionRequired = vi.fn((message?: string | null) => {
    this.playbackController = {
      ...this.playbackController,
      paused: true,
      playbackActionRequired: true,
      error: message
        ? { message, recoverable: true, code: "playback_action_required" }
        : null,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackRecovering = vi.fn((message?: string | null) => {
    this.playbackController = {
      ...this.playbackController,
      phase: "recovering",
      error: message
        ? { message, recoverable: true, code: "playback_recovering" }
        : null,
      chromeVisible: true,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackRecovered = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      phase: this.playbackController.paused ? "paused" : "playing",
      error: null,
      desiredMediaTimeMs: null,
      pendingClientOffsetMs: null,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackEnded = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      paused: true,
      phase: "paused",
      logicalPositionMs:
        this.playbackController.logicalRuntimeMs ?? this.playbackController.logicalPositionMs,
      nextUpVisible: this.playbackController.nextUpEntry !== null,
      nextUpCountdownMs:
        this.playbackController.nextUpEntry &&
        this.playbackController.autoplayNextEnabled &&
        !this.playbackController.autoplayNextCanceled
          ? 5_000
          : null,
    };
    this.emit("playback_controller_changed");
  });

  bridgePlaybackFatalError = vi.fn((message: string, code?: string | null) => {
    this.playbackController = {
      ...this.playbackController,
      phase: "failed",
      error: { message, recoverable: false, code: code ?? null },
    };
    this.emit("playback_controller_changed");
  });

  bridgeTimeUpdate = vi.fn((currentTimeMs: number, bufferedEndMs: number) => {
    const originMs =
      this.playbackController.playback?.session.selectedMethod === "DIRECT_FILE"
        ? 0
        : this.playbackController.playback?.lease.mediaTimeOriginMs ?? 0;
    const logicalPositionMs =
      this.playbackController.playback?.session.selectedMethod === "DIRECT_FILE"
        ? currentTimeMs
        : originMs + currentTimeMs;
    const nextUpVisible = this.shouldShowNextUp(
      this.playbackController.nextUpEntry,
      this.playbackController.logicalRuntimeMs,
      logicalPositionMs,
    );
    this.playbackController = {
      ...this.playbackController,
      logicalPositionMs,
      bufferedRanges: [
        {
          startMs: logicalPositionMs,
          endMs:
            this.playbackController.playback?.session.selectedMethod === "DIRECT_FILE"
              ? bufferedEndMs
              : originMs + bufferedEndMs,
        },
      ],
      phase: this.playbackController.paused ? "paused" : "playing",
      pendingDirectSeekPositionMs: null,
      desiredMediaTimeMs: null,
      autoplayNextCanceled: nextUpVisible
        ? this.playbackController.autoplayNextCanceled
        : false,
      nextUpVisible,
      nextUpCountdownMs: nextUpVisible ? this.playbackController.nextUpCountdownMs : null,
    };
    this.emit("playback_controller_changed");
  });

  bridgeDirectSeekApplied = vi.fn((currentTimeMs: number) => {
    const nextUpVisible = this.shouldShowNextUp(
      this.playbackController.nextUpEntry,
      this.playbackController.logicalRuntimeMs,
      currentTimeMs,
    );
    this.playbackController = {
      ...this.playbackController,
      logicalPositionMs: currentTimeMs,
      pendingDirectSeekPositionMs: null,
      phase: this.playbackController.paused ? "paused" : "playing",
      desiredMediaTimeMs: null,
      autoplayNextCanceled: nextUpVisible
        ? this.playbackController.autoplayNextCanceled
        : false,
      nextUpVisible,
      nextUpCountdownMs: nextUpVisible ? this.playbackController.nextUpCountdownMs : null,
    };
    this.emit("playback_controller_changed");
  });

  bridgeHlsFatalError = vi.fn(
    (errorType: string, details?: string | null, statusCode?: number | null) => {
      const recoverable =
        (statusCode === null || statusCode === undefined || statusCode >= 500) &&
        (errorType === "mediaError" ||
          errorType === "networkError" ||
          details === "manifestLoadError" ||
          details === "manifestLoadTimeout" ||
          details === "levelLoadError" ||
          details === "levelLoadTimeout" ||
          details === "fragLoadError" ||
          details === "fragLoadTimeout" ||
          details === "audioTrackLoadError");
      this.playbackController = {
        ...this.playbackController,
        phase: recoverable ? "recovering" : "failed",
        error: {
          message: details ?? "HLS playback failed.",
          recoverable,
          code: `hls:${errorType}`,
        },
        chromeVisible: true,
      };
      this.emit("playback_controller_changed");
    },
  );

  bridgeHlsRecovered = vi.fn(() => {
    this.playbackController = {
      ...this.playbackController,
      phase: this.playbackController.paused ? "paused" : "playing",
      error: null,
      desiredMediaTimeMs: null,
      pendingClientOffsetMs: null,
    };
    this.emit("playback_controller_changed");
  });

  playbackDecision = vi.fn(async (input: { mediaId: string; playbackProfile: PlaybackProfile; selectedAudioTrackIndex?: number | null; selectedSubtitleTrackIndex?: number | null }) => {
    const _profile = input.playbackProfile;
    const item = input.mediaId === "episode-1" ? this.playables["episode:episode-1"] : this.playables["movie:movie-1"];
    const decision: PlaybackDecision = {
      id: `decision:${input.mediaId}`,
      mediaId: input.mediaId,
      recommendedMethod: "DIRECT_FILE",
      candidateMethods: ["DIRECT_FILE", "HLS_REMUX", "HLS_TRANSCODE"],
      reasonCodes: [],
      mediaSource: {
        mediaSourceId: `source:${input.mediaId}`,
        displayName: item.displayTitle,
      },
      transcodePlanSummary: null,
      audioTracks: emptyAudioTracks(),
      audioTrackSwitchPolicy: "RESTART_PLAYBACK",
      subtitleTracks: emptySubtitleTracks(),
    };
    return { playbackDecision: decision };
  });

  startPlayback = vi.fn(async (input: { decisionId: string; startPositionMs?: number | null }) => {
    const mediaId = input.decisionId.replace("decision:", "");
    const playable =
      mediaId === "episode-1" ? this.playables["episode:episode-1"] : this.playables["movie:movie-1"];
    const now = Date.now();
    const positionMs = input.startPositionMs ?? 0;
    const payload: PlaybackStartPayload = {
      session: {
        id: `playback:${mediaId}`,
        authSessionId: "session-1",
        userId: "user-1",
        deviceId: "device-1",
        itemKind: playable.itemKind,
        itemId: playable.mediaId,
        mediaSourceId: `source:${mediaId}`,
        selectedMethod: "DIRECT_FILE",
        state: "READY",
        positionMs,
        runtimeMs: playable.bookmark?.runtimeMs ?? 6_960_000,
        selectedAudioTrackIndex: null,
        selectedSubtitleTrackIndex: null,
        startedAtMs: now,
        updatedAtMs: now,
        lastActivityAtMs: now,
        stoppedAtMs: null,
        workerAttached: false,
        terminalFailureSummary: null,
        activeLeaseId: `lease:${mediaId}`,
        activeLeaseExpiresAtMs: now + 900_000,
      },
      lease: {
        id: `lease:${mediaId}`,
        playbackSessionId: `playback:${mediaId}`,
        routeScope: "FILE",
        mediaTimeOriginMs: positionMs,
        requestedPositionMs: positionMs,
        createdAtMs: now,
        lastAccessedAtMs: now,
        expiresAtMs: now + 900_000,
      },
      delivery: {
        fileUrl: `/media/leases/lease:${mediaId}/file`,
        masterManifestUrl: null,
        variantManifestUrl: null,
      },
      audioTracks: emptyAudioTracks(),
      audioTrackSwitchPolicy: "RESTART_PLAYBACK",
      subtitleTracks: emptySubtitleTracks(),
      clientStartOffsetMs: 0,
      bookmarkPositionMs: playable.bookmark?.positionMs ?? null,
      seekAlignment: null,
    };
    return { startPlayback: payload };
  });

  seekPlaybackSession = vi.fn(async (input: { playbackSessionId: string; positionMs: number }) => {
    const payload: PlaybackSeekPayload = {
      session: {
        id: input.playbackSessionId,
        authSessionId: "session-1",
        userId: "user-1",
        deviceId: "device-1",
        itemKind: "MOVIE",
        itemId: "movie-1",
        mediaSourceId: "source:movie-1",
        selectedMethod: "HLS_REMUX",
        state: "READY",
        positionMs: input.positionMs,
        runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
        selectedAudioTrackIndex: null,
        selectedSubtitleTrackIndex: null,
        startedAtMs: Date.now(),
        updatedAtMs: Date.now(),
        lastActivityAtMs: Date.now(),
        stoppedAtMs: null,
        workerAttached: true,
        terminalFailureSummary: null,
        activeLeaseId: "lease:movie-1:seek",
        activeLeaseExpiresAtMs: Date.now() + 900_000,
      },
      lease: {
        id: "lease:movie-1:seek",
        playbackSessionId: input.playbackSessionId,
        routeScope: "HLS",
        mediaTimeOriginMs: input.positionMs,
        requestedPositionMs: input.positionMs,
        createdAtMs: Date.now(),
        lastAccessedAtMs: Date.now(),
        expiresAtMs: Date.now() + 900_000,
      },
      delivery: {
        fileUrl: null,
        masterManifestUrl: "/media/leases/lease:movie-1:seek/master.m3u8",
        variantManifestUrl: "/media/leases/lease:movie-1:seek/variant.m3u8",
      },
      audioTracks: emptyAudioTracks(),
      audioTrackSwitchPolicy: "RESTART_PLAYBACK",
      subtitleTracks: emptySubtitleTracks(),
      clientStartOffsetMs: 0,
      bookmarkPositionMs: input.positionMs,
      seekAlignment: null,
    };
    return { seekPlaybackSession: payload };
  });

  reportPlaybackProgress = vi.fn(async () => ({ reportPlaybackProgress: true }));
  recoverPlaybackLease = vi.fn(async (_leaseId: string, _positionMs: number) => {});
  pingPlaybackSession = vi.fn(async () => ({ pingPlaybackSession: true }));
  endPlaybackSession = vi.fn(async (_input: { playbackSessionId: string; positionMs: number }) => ({ endPlaybackSession: true }));

  bootstrapOwnerBrowser = vi.fn(
    async (username: string, displayName: string, _password: string, _device: DeviceRegistration) => {
      this.ownerBootstrapStatus = { allowed: false };
      this.auth = authenticatedAuth();
      this.playbackController = { ...DEFAULT_PLAYBACK_CONTROLLER };
      this.auth.viewer = {
        ...this.auth.viewer!,
        profile: {
          ...this.auth.viewer!.profile,
          username,
          display_name: displayName,
        },
      };
      this.connection = { ...DEFAULT_CONNECTION, state: "ready" };
      this.player = { state: "idle" };
      this.emit("auth_changed");
      return this.auth;
    },
  );

  signInBrowser = vi.fn(async () => {
    this.auth = authenticatedAuth();
    this.connection = { ...DEFAULT_CONNECTION, state: "ready" };
    this.player = { state: "idle" };
    this.playbackController = { ...DEFAULT_PLAYBACK_CONTROLLER };
    this.emit("auth_changed");
    return this.auth;
  });

  refreshBrowserSession = vi.fn(async () => {
    if (!this.auth.is_authenticated) {
      throw new Error("no restorable browser session");
    }
    this.connection = { ...DEFAULT_CONNECTION, state: "ready" };
    this.player = { state: "idle" };
    this.emit("auth_changed");
    return this.auth;
  });

  signOutBrowser = vi.fn(async () => {
    this.auth = signedOutAuth();
    this.connection = { ...DEFAULT_CONNECTION, state: "signed_out" };
    this.player = { state: "unauthenticated" };
    this.playbackController = { ...DEFAULT_PLAYBACK_CONTROLLER };
    this.emit("auth_changed");
    return true;
  });

  subscriptionsUrl(): string {
    return "ws://example.test/graphql";
  }

  subscribe(listener: (event: RuntimeEvent) => void): number {
    const id = this.nextListenerId++;
    this.listeners.set(id, listener);
    return id;
  }

  unsubscribe(listenerId: number): void {
    this.listeners.delete(listenerId);
  }

  authSnapshot(): AuthSnapshot {
    return this.auth;
  }

  connectionSnapshot(): ConnectionSnapshot {
    return this.connection;
  }

  playerShellSnapshot(): PlayerShellSnapshot {
    return this.player;
  }

  playbackControllerSnapshot(): PlaybackControllerSnapshot {
    return this.playbackController;
  }

  setPlayerShellUnavailable(): void {
    this.player = {
      state: this.auth.is_authenticated ? "unavailable" : "unauthenticated",
    };
    this.emit("player_shell_changed");
  }

  setPlayerShellIdle(): void {
    this.player = {
      state: this.auth.is_authenticated ? "idle" : "unauthenticated",
    };
    this.emit("player_shell_changed");
  }

  maybeRestoreBrowserSession = vi.fn(async () => false);

  dispose(): void {}

  restoreAuthenticated(input?: { role?: "admin" | "operator" | "user"; global?: string[] }) {
    this.auth = authenticatedAuth(input);
    this.connection = { ...DEFAULT_CONNECTION, state: "ready" };
    this.player = { state: "idle" };
    this.playbackController = { ...DEFAULT_PLAYBACK_CONTROLLER };
  }

  setPlaybackControllerState(patch: Partial<PlaybackControllerSnapshot>) {
    this.playbackController = {
      ...this.playbackController,
      ...patch,
    };
    this.emit("playback_controller_changed");
  }

  invalidateCatalogue(changedScopes?: string[]): void { this.emit("data_invalidated", changedScopes); }

  private emit(kind: RuntimeEvent["kind"], changedScopes?: string[]): void {
    const event: RuntimeEvent = {
      kind,
      changedScopes,
      authSnapshot: this.auth,
      connectionSnapshot: this.connection,
      playerShellSnapshot: this.player,
      playbackControllerSnapshot: this.playbackController,
    };
    for (const listener of this.listeners.values()) {
      listener(event);
    }
  }

  private detectPlaybackProfile(): PlaybackProfile {
    const video = document.createElement("video");
    const audio = document.createElement("audio");
    const supportsH264 = [
      'video/mp4; codecs="avc1.42E01E"',
      'video/mp4; codecs="avc1.4D401F"',
      'video/mp4; codecs="avc1.64001F"',
    ].some((mimeType) => video.canPlayType(mimeType).replace(/no/i, "").length > 0);
    const supportsAac = [
      'audio/mp4; codecs="mp4a.40.2"',
      'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
    ].some(
      (mimeType) =>
        audio.canPlayType(mimeType).replace(/no/i, "").length > 0 ||
        video.canPlayType(mimeType).replace(/no/i, "").length > 0,
    );
    const supportsMp3 = ["audio/mpeg", 'audio/mpeg; codecs="mp3"'].some(
      (mimeType) => audio.canPlayType(mimeType).replace(/no/i, "").length > 0,
    );
    return {
      browserFamily: "chrome",
      browserVersion: "123",
      supportedDirectPlayContainers: supportsH264 ? ["mp4"] : [],
      supportedVideoCodecs: supportsH264
        ? [{ codec: "h264", profiles: ["baseline", "main", "high"], maxLevel: "5.1" }]
        : [],
      supportedAudioCodecs: [
        ...(supportsAac ? [{ codec: "aac", maxChannels: 8 }] : []),
        ...(supportsMp3 ? [{ codec: "mp3", maxChannels: 2 }] : []),
      ],
      supportsNativeHls: false,
      supportsManagedHls: supportsH264 && supportsAac,
      supportsPlaybackRate: true,
      supportsPictureInPicture: true,
      supportsAirPlay: false,
      supportsNativeAudioTracks: false,
      supportsTextSubtitles: true,
      supportsImageSubtitles: false,
      supportsHdr: false,
      supportsDolbyVision: false,
      maxWidth: null,
      maxHeight: null,
      maxVideoBitDepth: null,
      maxVideoFrameRateMillifps: null,
      maxVideoRefFrames: null,
      supportsInterlacedVideo: false,
      supportsVideoRotation: true,
      supportsAnamorphicVideo: false,
      maxBitrateBps: null,
      bandwidthHintBps: null,
      supportsHlsFmp4: supportsH264 && supportsAac,
    };
  }

  private shouldShowNextUp(
    entry: PlaybackControllerSnapshot["nextUpEntry"],
    runtimeMs: number | null,
    positionMs: number,
  ): boolean {
    if (!entry || !runtimeMs) {
      return false;
    }
    return runtimeMs - positionMs <= 20_000;
  }
}

function renderApp(runtime: MockRuntime, path: string) {
  window.history.pushState({}, "", path);
  return render(<App runtimeFactory={async () => runtime} />);
}

async function expectWatchTransportTime(current: string, total: string) {
  await waitFor(() => {
    const time = document.querySelector(".watch-transport-time");
    expect(time?.querySelector("strong")?.textContent).toBe(current);
    expect(time?.querySelector("span")?.textContent).toBe(`/ ${total}`);
  });
}

describe("Volt browser player", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    FakeHls.isSupported.mockReturnValue(true);
    FakeHls.lastLoadedSource = null;
    FakeHls.loadSourceCallCount = 0;
    window.sessionStorage.clear();
    vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => undefined);
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("keeps music playing while browsing the guide and pauses it when the channel plays", async () => {
    const channel = { id: "news", name: "News", number: "1", group: "News", sourceName: "Tuner", programs: [] };
    const runtime = Object.assign(new MockRuntime(), {
      loadLiveTv: vi.fn().mockResolvedValue({ liveTv: { enabled: true, channels: [channel] } }),
      startLiveTv: vi.fn().mockResolvedValue({ startLiveTv: { id: "news-session", streamUrl: "/media/live-tv/news-session/index.m3u8" } }),
    });
    runtime.restoreAuthenticated();
    const tracks = ["One", "Two"].map(title => ({ id: title, title, artist: "Artist", durationMs: 60_000, streamUrl: `/music/${title}`, format: "FLAC", bitrateKbps: null, lyrics: null }));
    vi.stubGlobal("fetch", vi.fn(async (url: string) => String(url).includes("/media/live-tv/")
      ? new Response("#EXTM3U\n#EXTINF:4,\nsegment.ts\n")
      : Response.json({ data: { musicAlbums: [{ id: "album", title: "Album", artist: "Artist", tracks }] } })));
    const view = renderApp(runtime, "/player/music");
    fireEvent.click(await screen.findByRole("button", { name: "Album Artist" }));
    fireEvent.click(await screen.findByRole("button", { name: "▶ Play album" }));
    const audio = view.container.querySelector("audio")!;
    audio.currentTime = 24;
    const pause = vi.spyOn(audio, "pause");
    fireEvent.click(within(screen.getByRole("navigation", { name: "Browse shortcuts" })).getByRole("link", { name: "Live TV" }));
    const watchChannel = await screen.findByRole("button", { name: "Watch News" });
    expect(pause).not.toHaveBeenCalled();
    fireEvent.click(watchChannel);
    await waitFor(() => expect(runtime.startLiveTv).toHaveBeenCalledWith("news"));
    expect(pause).not.toHaveBeenCalled();
    fireEvent.playing(view.container.querySelector("video")!);
    expect(pause).toHaveBeenCalledOnce();
    expect(audio.currentTime).toBe(24);
    fireEvent.click(screen.getByRole("link", { name: "Open music" }));
    expect(view.container.querySelector("audio")).toBe(audio);
    expect(within(screen.getByRole("complementary", { name: "Up next" })).getByText("Two")).toBeInTheDocument();
  });

  it("shows a usable tap-to-play action after Safari blocks autoplay", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const play = vi.mocked(HTMLMediaElement.prototype.play)
      .mockRejectedValueOnce(new DOMException("The request is not allowed", "NotAllowedError"));
    const user = userEvent.setup();
    renderApp(runtime, "/player/films/arrival");
    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));
    const action = await screen.findByRole("button", { name: "Tap to play" });
    expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
    play.mockImplementation(function (this: HTMLMediaElement) {
      this.dispatchEvent(new Event("play"));
      return Promise.resolve();
    });
    await user.click(action);
    expect(screen.queryByRole("button", { name: "Tap to play" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Pause playback" })).toBeInTheDocument();
  });

  it("uses iPhone native fullscreen and reflects entering and leaving it", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/films/arrival");
    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));
    const video = document.querySelector("video")! as HTMLVideoElement & {
      webkitEnterFullscreen: () => void; webkitExitFullscreen: () => void; webkitDisplayingFullscreen: boolean;
    };
    video.webkitEnterFullscreen = vi.fn(() => {
      video.webkitDisplayingFullscreen = true;
      video.dispatchEvent(new Event("webkitbeginfullscreen"));
    });
    video.webkitExitFullscreen = vi.fn(() => {
      video.webkitDisplayingFullscreen = false;
      video.dispatchEvent(new Event("webkitendfullscreen"));
    });
    await user.click(screen.getByRole("button", { name: "Fullscreen" }));
    expect(video.webkitEnterFullscreen).toHaveBeenCalledOnce();
    await user.click(screen.getByRole("button", { name: "Exit fullscreen" }));
    expect(video.webkitExitFullscreen).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Fullscreen" })).toBeInTheDocument();
  });

  it("redirects unauthenticated viewers to sign-in", async () => {
    const runtime = new MockRuntime();
    renderApp(runtime, "/player");

    expect(
      await screen.findByRole("heading", { level: 1, name: "Sign in" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign in" })).toBeInTheDocument();
  });

  it("restores a browser session back into the player home", async () => {
    const runtime = new MockRuntime();
    runtime.refreshBrowserSession = vi.fn(async () => {
      runtime.restoreAuthenticated();
      return runtime.authSnapshot();
    });

    renderApp(runtime, "/player");

    await waitFor(() => expect(runtime.refreshBrowserSession).toHaveBeenCalled());
    expect(runtime.maybeRestoreBrowserSession).not.toHaveBeenCalled();
    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: "Movies" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: "Shows" })).toBeInTheDocument();
    expect(await screen.findByText("Continue Watching")).toBeInTheDocument();
  });

  it("uses the hint-based restore path on the sign-in route", async () => {
    const runtime = new MockRuntime();
    runtime.maybeRestoreBrowserSession = vi.fn(async () => {
      runtime.restoreAuthenticated();
      return true;
    });

    renderApp(runtime, "/player/sign-in");

    await waitFor(() => expect(runtime.maybeRestoreBrowserSession).toHaveBeenCalled());
    expect(runtime.refreshBrowserSession).not.toHaveBeenCalled();
    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
  });

  it("bootstraps the first owner into the player home", async () => {
    const runtime = new MockRuntime();
    runtime.ownerBootstrapStatus = { allowed: true };
    const user = userEvent.setup();

    renderApp(runtime, "/player/sign-in");

    expect(
      await screen.findByRole("heading", { level: 1, name: "Create the owner account" }),
    ).toBeInTheDocument();
    await user.type(screen.getByLabelText("Username"), "admin");
    await user.type(screen.getByLabelText("Display name"), "Admin");
    await user.type(screen.getByLabelText(/^Password$/), "admin-password");
    await user.type(screen.getByLabelText("Confirm password"), "admin-password");
    await user.click(screen.getByRole("button", { name: "Create owner" }));

    // Each browser now registers its own device id so it can be approved.
    expect(runtime.bootstrapOwnerBrowser).toHaveBeenCalledWith(
      "admin",
      "Admin",
      "admin-password",
      expect.objectContaining({ clientDeviceId: expect.stringMatching(/^volt-web-/) }),
    );
    // Signing in rebuilds the app, and the welcome has to survive that.
    expect(await screen.findByRole("link", { name: "Set up your server" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "I'll do this later" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
  });

  it("keeps a playing trailer mounted when window focus refreshes the title", async () => {
    const runtime = Object.assign(new MockRuntime(), {prepareTrailer: vi.fn(async () => ({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}}))});
    runtime.restoreAuthenticated();
    renderApp(runtime,"/player/films/arrival");
    fireEvent.click(await screen.findByRole("button",{name:"Trailer"}));
    await waitFor(() => expect(document.querySelector(".trailer-dialog video")).not.toBeNull());
    const video = document.querySelector(".trailer-dialog video");
    const calls = runtime.loadPlayerTitle.mock.calls.length;
    fireEvent(window,new Event("focus"));
    await waitFor(() => expect(runtime.loadPlayerTitle.mock.calls.length).toBeGreaterThan(calls));
    expect(document.querySelector(".trailer-dialog video")).toBe(video);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("shows the server handoff only for viewers with admin access", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player");
    expect(await screen.findByRole("link", { name: "Server" })).toBeInTheDocument();

    cleanup();

    const userRuntime = new MockRuntime();
    userRuntime.restoreAuthenticated({ role: "user", global: [] });
    renderApp(userRuntime, "/player");

    await screen.findByRole("heading", { level: 1, name: "Home" });
    expect(screen.queryByRole("link", { name: "Server" })).not.toBeInTheDocument();
  });

  it.each([["library_admin", "/admin/library"], ["users_manage", "/admin/users"]])(
    "opens the permitted server settings for %s", async (grant, destination) => {
      const runtime = new MockRuntime();
      runtime.restoreAuthenticated({ role: "operator", global: [grant] });
      renderApp(runtime, "/player/settings");
      expect(await screen.findByRole("link", { name: "Manage server" })).toHaveAttribute("href", destination);
      expect(screen.getByRole("link", { name: "Server" })).toHaveAttribute("href", destination);
      expect(await screen.findByText("Details unavailable")).toBeInTheDocument();
    },
  );

  it("retries missing server details and shows the returned identity", async () => {
    const runtime = Object.assign(new MockRuntime(), {
      loadServerIdentity: vi.fn().mockResolvedValueOnce({ serverIdentity: null })
        .mockResolvedValue({ serverIdentity: { name: "Den", version: "1.2.3" } }),
    });
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Retry server details" }));
    expect(await screen.findByText("Den")).toBeInTheDocument();
    expect(screen.getByText("1.2.3")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry server details" })).not.toBeInTheDocument();
  });

  it("TV owners cannot see server administration, but keep player settings", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 VIDAA/7.0");
    try {
      const runtime = new MockRuntime(); runtime.restoreAuthenticated();
      renderApp(runtime, "/player/settings");
      await screen.findByRole("heading", { name: "Settings" });
      expect(screen.queryByRole("link", { name: "Server" })).not.toBeInTheDocument();
      expect(screen.queryByRole("link", { name: /Manage server/ })).not.toBeInTheDocument();
      expect(screen.getByRole("heading", { name: "Playback" })).toBeInTheDocument();
    } finally { agent.mockRestore(); }
  });

  it("keyboard navigation and account menu close predictably", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    renderApp(runtime, "/player");
    const movies = await screen.findByRole("link", { name: "Movies" });
    movies.focus(); fireEvent.keyDown(movies, {key:"ArrowRight"});
    expect(screen.getByRole("link", {name:"Shows"})).toHaveFocus();
    const summary = screen.getByLabelText("Account menu");
    const menu = summary.closest("details")!;
    menu.open = true;
    fireEvent.keyDown(summary, {key:"Escape"});
    expect(menu.open).toBe(false); expect(summary).toHaveFocus();
    expect(screen.getByRole("link", {name:"Skip to content"})).toHaveAttribute("href", "#browse-content");
  });

  it.each(["movies", "series"])("opens a library whose slug is %s without redirecting home", async (slug) => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const source = runtime.playerLibrariesBySlug.films;
    const library = { ...source.library, slug, name: "My collection" };
    runtime.playerLibrariesBySlug[slug] = { ...source, library };
    runtime.playerLibraries = [library];
    renderApp(runtime, `/player/${slug}`);
    expect(await screen.findByRole("heading", { level: 1, name: "My collection" })).toBeInTheDocument();
    expect(window.location.pathname).toBe(`/player/${slug}`);
    expect(runtime.loadPlayerLibrary).toHaveBeenCalledWith(slug, { limit: 60, offset: 0 });
    expect(await screen.findByRole("link", { name: /Arrival/ })).toBeInTheDocument();
  });

  it("shows saved YouTube links in a library with no local titles", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const source = runtime.playerLibrariesBySlug.films;
    const library = { ...source.library, slug: "other-videos", name: "Other videos" };
    const url = "https://www.youtube.com/watch?v=M7lc1UVf-VE";
    runtime.playerLibrariesBySlug["other-videos"] = {
      ...source, library, items: [], totalCount: 0,
      externalVideos: [{ id: "M7lc1UVf-VE", title: "Sample video", url, channel: "Creator channel",
        thumbnailUrl: "https://i.ytimg.com/vi/M7lc1UVf-VE/hqdefault.jpg" }],
    };
    runtime.playerLibraries = [library];

    renderApp(runtime, "/player/other-videos");

    const link = await screen.findByRole("link", { name: "Sample video (opens on YouTube)" });
    expect(link.closest("ul")).toHaveClass("library-video-grid");
    expect(link).toHaveAttribute("href", url);
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveTextContent("Creator channel");
    expect(link.querySelector("img")).toHaveAttribute("src", "https://i.ytimg.com/vi/M7lc1UVf-VE/hqdefault.jpg");
    expect(screen.getByText("1 title")).toBeInTheDocument();
    expect(screen.queryByText("No titles here yet")).not.toBeInTheDocument();
    expect(link.querySelector("img")).toHaveAttribute("src", "https://i.ytimg.com/vi/M7lc1UVf-VE/hqdefault.jpg");
    expect(link.closest("section")).toHaveAccessibleName("YouTube videos");
  });

  it("loads the next 60 titles when remote focus reaches the last rows", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const source = runtime.playerLibrariesBySlug.films;
    const template = source.items[0];
    const all = Array.from({ length: 130 }, (_, index) => ({
      ...template, titleRef: `movie:m${index}`, titleId: `m${index}`, playableRef: `movie:m${index}`,
      title: `Film ${index}`, titleSlug: `film-${index}`,
    }));
    runtime.loadPlayerLibrary.mockImplementation(async (_slug: string, options?: { limit: number; offset: number }) => {
      const { limit = 60, offset = 0 } = options ?? {};
      return { playerLibrary: { ...source, totalCount: all.length, items: all.slice(offset, offset + limit) } };
    });

    renderApp(runtime, "/player/films");

    await screen.findByRole("link", { name: /Film 59\b/ });
    expect(screen.queryByRole("navigation", { name: "Library pages" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Film 60\b/ })).not.toBeInTheDocument();

    // Finding a link by role among this many cards can take over a second on a busy machine.
    act(() => screen.getByRole("link", { name: /Film 50\b/ }).focus());
    expect(await screen.findByRole("link", { name: /Film 60\b/ }, { timeout: 4000 })).toBeInTheDocument();
    expect(runtime.loadPlayerLibrary).toHaveBeenLastCalledWith("films", { limit: 60, offset: 60 });

    act(() => screen.getByRole("link", { name: /Film 119\b/ }).focus());
    expect(await screen.findByRole("link", { name: /Film 129\b/ }, { timeout: 4000 })).toBeInTheDocument();
    expect(runtime.loadPlayerLibrary).toHaveBeenLastCalledWith("films", { limit: 60, offset: 120 });
  }, 15_000);

  it("uses landscape artwork for downloads in a custom-named YouTube library", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const source = runtime.playerLibrariesBySlug.films;
    const library = { ...source.library, kind: "MIXED" as const, slug: "creator-archive",
      name: "Creator archive", collectionType: "youtube" };
    runtime.playerLibrariesBySlug[library.slug] = {
      ...source, library, totalCount: 1,
      items: [{ ...source.items[0], title: "Downloaded video",
        posterUrl: "/portrait.webp", backdropUrl: "/landscape.webp" }],
    };
    runtime.playerLibraries = [library];

    renderApp(runtime, "/player/creator-archive");

    const download = await screen.findByRole("link", { name: /Downloaded video/ });
    expect(download.closest(".expandable-grid")).toHaveClass("library-video-grid");
    expect(download.querySelector("img")).toHaveAttribute("src", "/landscape.webp");
    expect(download).toHaveAttribute("aria-expanded", "false");
  });

  it("refreshes the open catalogue after an ingest event", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player/films");
    await screen.findByRole("heading", { level: 1, name: "Films" });
    runtime.playerLibrariesBySlug.films = {
      ...runtime.playerLibrariesBySlug.films,
      items: runtime.playerLibrariesBySlug.films.items.map((item) => ({ ...item, title: "Newly scanned title" })),
    };
    runtime.invalidateCatalogue();
    expect(await screen.findByRole("link", { name: /Newly scanned title/ })).toBeInTheDocument();
    expect(runtime.loadPlayerLibrary).toHaveBeenCalledTimes(2);
  });

  it.each([false, true])("uses a desktop grid or phone rail for landscape Home artwork (phone=%s)", async phone => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: phone && query.includes("700px"), addEventListener() {}, removeEventListener() {},
    }));
    try {
      const runtime = new MockRuntime();
      runtime.restoreAuthenticated();
      const {library, items} = runtime.playerHome.recentRails[0];
      items[0] = {...items[0], backdropUrl: "/landscape.jpg", posterUrl: "/portrait.jpg"};
      renderApp(runtime, "/player");
      const recent = await screen.findByRole("region", {name: `Recently added to ${library.name}`});
      expect(recent.querySelector(".catalog-grid") !== null).toBe(!phone);
      expect(recent.querySelector(".browse-shelf-items") !== null).toBe(phone);
      expect(recent.querySelector(".browse-title img")).toHaveAttribute("src", "/landscape.jpg");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("adds Movies to the menu once a new library has been counted", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadDiscoveryNavigation.mockResolvedValue({discoveryNavigation:{movies:0,shows:0,anime:0}});
    renderApp(runtime,"/player");
    const menu = await screen.findByRole("navigation", {name:"Main navigation"});
    expect(within(menu).queryByRole("link",{name:"Movies"})).not.toBeInTheDocument();
    runtime.loadDiscoveryNavigation.mockResolvedValue({discoveryNavigation:{movies:1,shows:0,anime:0}});
    expect(await within(menu).findByRole("link",{name:"Movies"},{timeout:7000})).toBeVisible();
  }, 10_000);

  it("uses server shelf order and hides empty media navigation", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadDiscoveryNavigation.mockResolvedValue({discoveryNavigation:{movies:100,shows:0,anime:0}});
    runtime.loadDiscoveryHome.mockResolvedValue({discoveryHome:{shelves:["Because You Like Crime","Recently Added","Hidden Gems"].map((label,n)=>({id:String(n),page:{requestId:String(n),surface:"for_you",label,items:[]}}))}});
    renderApp(runtime,"/player");
    await screen.findByRole("heading",{name:"Hidden Gems"});
    const section=screen.getByRole("region",{name:"Your discovery shelves"});
    expect([...section.querySelectorAll("h3")].map(node=>node.textContent)).toEqual(["Because You Like Crime","Recently Added","Hidden Gems"]);
    expect(screen.queryByRole("link",{name:"Shows"})).not.toBeInTheDocument();
    expect(screen.queryByRole("link",{name:"Anime"})).not.toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("link",{name:"Movies"}));
    await waitFor(()=>expect(runtime.loadDiscoveryHome).toHaveBeenCalledWith("movies"));
    expect(runtime.loadDiscoveryCatalog).toHaveBeenCalledWith("movies",0);
  });

  it("fills in the menu after a brief failure without showing an error", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadDiscoveryNavigation.mockRejectedValueOnce(new Error("starting"));
    renderApp(runtime, "/player");
    await waitFor(() => expect(runtime.loadDiscoveryNavigation).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("link", { name: "Movies" }, { timeout: 3_000 })).toBeInTheDocument();
    expect(screen.queryByText(/Browse categories couldn’t load/)).not.toBeInTheDocument();
  });

  it("labels only the selected episode, including specials and incomplete catalogue entries", () => {
    const special = {...NEXT_UP_ENTRY, seasonSlug: "season-0", subtitle: "Episode 12"};
    expect(episodePlayLabel(special.playableRef, {entry: special})).toBe("Play S0 EP12");
    expect(episodePlayLabel(EPISODE_CONTINUE.playableRef, {entry: special})).toBe("Play");
    expect(episodePlayLabel(special.playableRef, {entry: {...special, subtitle: null}, fallback: "Play next"})).toBe("Play next");
    expect(episodePlayLabel(ARRIVAL_CONTINUE.playableRef, {entry: special})).toBe("Play");
  });

  it("plays the next episode from Continue Watching without a second row", async () => {
    const runtime=new MockRuntime();runtime.restoreAuthenticated();
    runtime.playerHome={...runtime.playerHome,continueWatching:[{...NEXT_UP_ENTRY,positionMs:0,updatedAtMs:0,resumable:false}]};
    renderApp(runtime,"/player");
    const play=await screen.findByRole("link",{name:"Play S1 EP2 Station Eleven — Hawk from a Handsaw"});
    expect(play).toHaveAttribute("href","/player/watch/episode%3Aepisode-2");
    expect(screen.queryByRole("heading",{name:"Next Up"})).not.toBeInTheDocument();
  });

  it.each(["Android TV", "Mozilla/5.0 (Windows NT 10.0) Chrome/153.0"])("announces a film on Continue Watching as a film on %s", async agent => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent);
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.playerHome = { ...runtime.playerHome, continueWatching: [{ ...ARRIVAL_CONTINUE, positionMs: 0, resumable: false },
      { ...NEXT_UP_ENTRY, subtitle: null, seasonSlug: null, positionMs: 0, updatedAtMs: 0, resumable: false }] };
    renderApp(runtime, "/player");
    expect(await screen.findByRole("link", { name: "Play Arrival" })).toHaveAttribute("href", "/player/watch/movie%3Amovie-1");
    // An episode without a number still says that it is one.
    expect(screen.getByRole("link", { name: "Play next episode: Station Eleven — Hawk from a Handsaw" })).toBeInTheDocument();
  });

  it.each(["/player/a/b/c/d", "/player/films/arrival/season", "/player/browse/nothing"])("says that %s leads nowhere and offers a way home", async path => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    renderApp(runtime, path);
    expect(await screen.findByRole("heading", { level: 1, name: "Page not found" })).toBeInTheDocument();
    expect(screen.getByText("There is nothing at this address.")).toBeInTheDocument();
    await waitFor(() => expect(document.title).toBe("Page not found · VOLT"));
    expect(window.location.pathname).toBe(path);
    await userEvent.setup().click(screen.getByRole("link", { name: "Go home" }));
    expect(await screen.findByRole("region", { name: "Featured title" })).toBeInTheDocument();
    expect(window.location.pathname).toBe("/player");
  });

  it("shows the same page for a library that is unknown or hidden, and gives a TV remote the way home", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadPlayerLibrary = vi.fn(async () => ({ playerLibrary: null })) as never;
    renderApp(runtime, "/player/nothing");
    expect(await screen.findByRole("heading", { name: "Page not found" })).toBeInTheDocument();
    expect(screen.getByText(/If you expected a library here, ask the person who runs this server/)).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Library" })).toBeNull();
    expect(screen.getByRole("link", { name: "Go home" })).toHaveClass("primary-button");
  });

  it("reports a library that failed to load as a failure, not as a missing page", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadPlayerLibrary = vi.fn(async () => { throw new Error("offline"); }) as never;
    renderApp(runtime, "/player/films");
    expect(await screen.findByText(/offline/)).toHaveClass("error-card");
    expect(screen.queryByRole("heading", { name: "Page not found" })).toBeNull();
  });

  it("shows the same page for a title or season that is gone", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    runtime.loadPlayerTitle = vi.fn(async () => ({ playerTitle: null })) as never;
    runtime.loadPlayerSeason = vi.fn(async () => ({ playerSeason: null })) as never;
    const view = renderApp(runtime, "/player/films/gone");
    expect(await screen.findByRole("heading", { name: "Page not found" })).toBeInTheDocument();
    expect(screen.getByText("This title is no longer available in your library.")).toBeInTheDocument();
    view.unmount();
    renderApp(runtime, "/player/shows/gone/season/season-1");
    expect(await screen.findByText("This season is no longer available.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Go home" })).toBeInTheDocument();
  });

  it("leaves the description out of a title that has none", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    const { playerTitle } = await runtime.loadPlayerTitle("films", "arrival") as { playerTitle: object };
    runtime.loadPlayerTitle = vi.fn(async () => ({ playerTitle: { ...playerTitle, summary: null } })) as never;
    renderApp(runtime, "/player/films/arrival");
    await screen.findByRole("heading", { level: 1, name: "Arrival" });
    await userEvent.setup().click(screen.getByRole("button", { name: "Details" }));
    expect(screen.getByRole("heading", { name: "About Arrival" })).toBeInTheDocument();
    expect(document.querySelector(".preview-summary")).toBeNull();
  });

  it("makes Continue Watching artwork the resume target with progress over the image", async () => {
    const runtime=new MockRuntime();runtime.restoreAuthenticated();
    renderApp(runtime,"/player");
    const shelf=await screen.findByRole("region",{name:"Continue Watching"});
    const movie=within(shelf).getByRole("link",{name:"Resume Arrival"});
    expect(movie).toHaveAttribute("href","/player/watch/movie%3Amovie-1");
    expect(movie).toHaveAccessibleDescription(/left$/);
    expect(movie.querySelector(".browse-caption span")).toHaveTextContent(/left$/);
    expect(movie.querySelector(".continue-artwork .progress-meter-fill")).toHaveStyle({width:`${ARRIVAL_BOOKMARK.positionMs / ARRIVAL_BOOKMARK.runtimeMs! * 100}%`});
    expect(movie.querySelector(".continue-artwork .continue-play-icon svg")).toBeTruthy();
    expect(within(shelf).getAllByRole("link")).toHaveLength(2);
    expect(within(shelf).queryByText("Details")).not.toBeInTheDocument();
    expect(within(shelf).queryByText("Resume")).not.toBeInTheDocument();
    const episode=within(shelf).getByRole("link",{name:"Resume Station Eleven — Wheel of Fire"});
    expect(episode).toHaveAttribute("href","/player/watch/episode%3Aepisode-1");
    expect(episode.querySelector(".browse-caption strong")).toHaveTextContent("Station Eleven");
    expect(episode.querySelector(".browse-caption span")).toHaveTextContent("Wheel of Fire");
  });

  it("does not reload recommendation shelves for background job progress", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player");
    await screen.findByRole("heading", {level: 1, name: "Home"});
    await waitFor(()=>expect(runtime.loadPlayerHome).toHaveBeenCalledTimes(1));
    const before = runtime.loadPlayerHome.mock.calls.length;
    await act(async () => {
      runtime.invalidateCatalogue(["jobs", "operations", "audit"]);
      await new Promise(resolve => setTimeout(resolve, 300));
    });
    expect(runtime.loadPlayerHome).toHaveBeenCalledTimes(before);
  });

  it("shows the complete hydrated metadata row on the featured title", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    runtime.playerTitles["films/arrival"] = { ...runtime.playerTitles["films/arrival"], runtimeMs: 7_560_000,
      metadata: { year: 2016, combinedRating: 8.3, officialRating: "12", genres: [], ratings: [] },
      mediaFeatures: ["4K", "HDR", "Dolby Atmos", "Dolby Vision"] };
    renderApp(runtime, "/player");
    const hero = await screen.findByRole("region", { name: "Featured title" });
    await waitFor(() => expect(hero.textContent).toMatch(/2016.*8\.3.*12.*2h 6m.*4K.*HDR.*Dolby Atmos.*Dolby Vision/));
  });

  it.each([
    ["Windows desktop on a 4K display", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/153.0", "standard"],
    ["iPad browser", "Mozilla/5.0 (iPad; CPU OS 19_0 like Mac OS X) Version/19.0 Safari/605.1", "standard"],
    ["Tizen television", "Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.5) TV Safari/537.36", "television"],
    ["Native Android TV", "Mozilla/5.0 (Linux; Android; wv) Chrome/153.0 Android TV", "television"],
  ])("restricts the TV presentation by device identity: %s", async (_, userAgent, device) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
    vi.stubGlobal("innerWidth", 3840);
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player");
    await screen.findByRole("heading", { name: "Home", level: 1 });
    expect(document.querySelector(".volt-presentation")).toHaveAttribute("data-device", device);
    const footer = document.querySelector(".tv-home-hints");
    if (device === "television") {
      expect(footer).toBe(document.getElementById("browse-content")?.nextElementSibling);
      expect(footer).toHaveTextContent("Browse");
      expect(footer?.querySelector("a, button, input, [tabindex]")).toBeNull();
      expect(footer?.textContent?.includes("Options")).toBe(userAgent.endsWith("Android TV"));
    } else {
      expect(footer).toBeNull();
    }
  });

  it("gives each show one place in Up next on a TV", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android; wv) Chrome/153.0 Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    runtime.playerHome = { ...runtime.playerHome, continueWatching: [EPISODE_CONTINUE],
      nextUp: [NEXT_UP_ENTRY, { ...NEXT_UP_ENTRY, playableRef: "episode:other", titleSlug: "severance", title: "Severance" }] };
    renderApp(runtime, "/player");
    const shelf = (await screen.findByRole("heading", { name: "Up next for you" })).closest(".home-continue") as HTMLElement;
    expect(Array.from(shelf.querySelectorAll(".continue-play .browse-caption strong")).map(name => name.textContent)).toEqual(["Station Eleven", "Severance"]);
  });

  it("keeps menu links that would repeat another link or open an empty page out of the way", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player");
    const menu = await screen.findByRole("navigation", { name: "Main navigation" });
    expect(await within(menu).findByRole("link", { name: "Movies" })).toBeInTheDocument();
    await waitFor(() => expect(runtime.loadSavedLists).toHaveBeenCalled(), { timeout: 3_000 });
    expect(within(menu).queryByRole("link", { name: "Library" })).not.toBeInTheDocument();
    expect(within(menu).queryByRole("link", { name: "Collections" })).not.toBeInTheDocument();
    cleanup();

    const withExtras = new MockRuntime();
    withExtras.restoreAuthenticated();
    withExtras.loadSavedLists.mockResolvedValue({ collections: [], playlists: [{ id: "p1", name: "Tonight", itemIds: [], titles: [] }] } as never);
    withExtras.playerLibraries = [...withExtras.playerLibraries, { ...withExtras.playerLibraries[0], id: "home-videos", slug: "home-videos", name: "Home videos", kind: "MIXED" }];
    renderApp(withExtras, "/player");
    const fullMenu = await screen.findByRole("navigation", { name: "Main navigation" });
    expect(await within(fullMenu).findByRole("link", { name: "Collections" }, { timeout: 3_000 })).toBeInTheDocument();
    expect(within(fullMenu).getByRole("link", { name: "Library" })).toBeInTheDocument();
  });

  it("renders home, library, title, and season flows with slug routes", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player");

    expect(await screen.findByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(screen.queryByText("Next Up")).not.toBeInTheDocument();
    expect(await screen.findByText("Wheel of Fire")).toBeInTheDocument();
    await user.click(screen.getByRole("link", {name:"Browse libraries"}));
    await user.click(await screen.findByRole("link", { name: "Films" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Films" })).toBeInTheDocument();
    await user.click(screen.getByRole("link", { name: /Arrival/ }));
    expect(await screen.findByRole("region", { name: "Arrival details" })).toBeInTheDocument();
    expect(window.location.pathname).toBe("/player/films");
    expect(screen.getByRole("button", { name: "Resume" })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Details" }));
    await user.click(screen.getByRole("link", { name: /Open full title details/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Arrival" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Resume at/i })).toBeInTheDocument();

    await user.click(screen.getByRole("link", {name:"Browse libraries"}));
    await user.click((await screen.findAllByRole("link", { name: "Shows" })).find(link=>link.getAttribute("href")==="/player/shows")!);
    expect(await screen.findByRole("heading", { level: 1, name: "Shows" })).toBeInTheDocument();
    await user.click(screen.getByRole("link", { name: /Station Eleven/ }));
    expect(await screen.findByRole("region", { name: "Station Eleven details" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /Wheel of Fire/ })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Details" }));
    await user.click(screen.getByRole("link", { name: /Open full title details/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Station Eleven" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Play S1 EP2" })).toBeInTheDocument();
    await user.click(screen.getByRole("link", { name: "Open season" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Season 1" })).toBeInTheDocument();
    expect(screen.getByText("Wheel of Fire")).toBeInTheDocument();
    const episodeActions = screen.getAllByRole("link", { name: "Play S1 EP2" });
    expect(episodeActions).toHaveLength(2);
    for (const action of episodeActions) expect(action).toHaveAttribute("href", "/player/watch/episode%3Aepisode-2");
  });

  it.each([false, true])("expands in place, saves, closes and resumes (phone=%s)", async (phone) => {
    vi.stubGlobal("matchMedia", vi.fn((query: string) => ({ matches: phone && query.includes("700px"), addEventListener() {}, removeEventListener() {} })));
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/films");
    const trigger = await screen.findByRole("link", { name: /Arrival/ });
    await user.click(trigger);
    expect(await screen.findByRole("heading", { level: 2, name: "Arrival" })).toHaveFocus();
    expect(window.location.pathname).toBe("/player/films");
    expect(screen.getByRole("button", { name: "Trailer" })).toBeEnabled();
    const save = screen.getByRole("button", { name: "My List" });
    await user.click(save);
    expect(runtime.setUserItemFavorite).toHaveBeenCalledWith("movie:movie-1", true);
    expect(save).toHaveAttribute("aria-pressed", "true");
    runtime.invalidateCatalogue();
    await waitFor(() => expect(runtime.loadPlayerLibrary).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("region", { name: "Arrival details" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Arrival details" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.click(await screen.findByRole("button", { name: "Resume" }));
    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledWith(expect.objectContaining({
      startPositionMs: ARRIVAL_BOOKMARK.positionMs,
    })));
  });

  it("transfers TV remote focus to the committed Search page and its existing search box on reselection", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const geometry = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
      left:0, top:0, right:100, bottom:50, width:100, height:50, x:0, y:0, toJSON:() => ({})
    });
    try {
      const runtime = new MockRuntime(); runtime.restoreAuthenticated();
      renderApp(runtime, "/player");
      const menu = await screen.findByRole("navigation", {name:"Main navigation"});
      const search = within(menu).getByRole("link", {name:"Search"});
      const remote = userEvent.setup();
      search.focus();
      await remote.keyboard("{Enter}");
      // The remote types on the on-screen keys; a hardware keyboard still reaches the same field.
      const input = await screen.findByRole("searchbox", {name:"Search your library"});
      const firstKey = screen.getByRole("button", {name:"A"});
      expect(firstKey).toHaveFocus();
      await remote.keyboard("arrival");
      expect(input).toHaveValue("arrival");
      search.focus();
      await remote.keyboard("{Enter}");
      expect(firstKey).toHaveFocus();
    } finally { geometry.mockRestore(); agent.mockRestore(); }
  });

  it("focuses the TV menu on Home Back and passes the second Back to the native host", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("VIDAA/7.0");
    try {
      const runtime = new MockRuntime();
      runtime.restoreAuthenticated();
      renderApp(runtime, "/player");
      await screen.findByRole("navigation", { name: "Browse shortcuts" });
      expect(fireEvent.keyDown(document.body, { key: "Unidentified", keyCode: 461 })).toBe(false);
      const home = within(screen.getByRole("navigation", {name: "Main navigation"})).getByRole("link", {name: "Home"});
      expect(home).toHaveFocus();
      expect(fireEvent.keyDown(home, { key: "Unidentified", keyCode: 461 })).toBe(true);
    } finally { agent.mockRestore(); }
  });

  it.each([461, 10009])("holds OK for movie details and returns to the playable card with TV Back (%s)", async (keyCode) => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("VIDAA/7.0");
    try {
      const runtime = new MockRuntime(); runtime.restoreAuthenticated();
      renderApp(runtime, "/player/films");
      const trigger = await screen.findByRole("button", { name: "Resume Arrival" });
      expect(trigger).toHaveAttribute("aria-description", "Hold OK for details");
      trigger.focus();
      expect(fireEvent.keyDown(trigger, { key: "Enter" })).toBe(false);
      await screen.findByRole("heading", { level: 1, name: "Arrival" });
      const play = screen.getByRole("link", {name: /Resume at/i});
      await waitFor(() => expect(play).toHaveFocus());
      expect(fireEvent.keyUp(play, { key: "Enter" })).toBe(false);
      expect(window.location.pathname).toBe("/player/films/arrival");
      expect(screen.getByRole("link", { name: /Resume at/i })).toBeEnabled();
      expect(runtime.startPlayback).not.toHaveBeenCalled();
      fireEvent.keyDown(play, {key:"Unidentified", keyCode});
      await waitFor(() => expect(screen.getByRole("button", { name: "Resume Arrival" })).toHaveFocus());
      expect(window.location.pathname).toBe("/player/films");
    } finally { agent.mockRestore(); }
  });

  it("plays the focused TV library card directly and restores that card after Back", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    try {
      const runtime = new MockRuntime(); runtime.restoreAuthenticated();
      renderApp(runtime, "/player/films");
      const trigger = await screen.findByRole("button", { name: "Resume Arrival" });
      trigger.focus();
      await userEvent.setup().keyboard("{Enter}");
      await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledWith(expect.objectContaining({ startPositionMs: ARRIVAL_BOOKMARK.positionMs })));
      expect(window.location.pathname).toMatch(/^\/player\/watch\//);
      expect(screen.queryByRole("region", { name: "Arrival details" })).toBeNull();
      await screen.findByRole("heading", { name: "Arrival" });
      act(() => runtime.setPlaybackControllerState({ phase: "playing", chromeVisible: false }));
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(screen.getByRole("button", { name: "Resume Arrival" })).toHaveFocus());
    } finally { agent.mockRestore(); }
  });

  it("opens the TV featured movie from More info and returns Home with Android Back", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    try {
      const runtime = new MockRuntime(); runtime.restoreAuthenticated();
      renderApp(runtime, "/player");
      const feature = await screen.findByRole("region", { name: "Featured title" });
      const moreInfo = within(feature).getByRole("link", { name: "More info" });
      expect(moreInfo).toHaveAttribute("href", "/player/films/arrival");
      expect(within(feature).getByRole("button", { name: /Resume/ })).toBeEnabled();
      await userEvent.setup().click(moreInfo);
      await screen.findByRole("heading", { level: 1, name: "Arrival" });
      const play = screen.getByRole("link", {name: /Resume at/i});
      await waitFor(() => expect(play).toHaveFocus());
      expect(runtime.startPlayback).not.toHaveBeenCalled();
      expect(fireEvent.keyDown(play, { key: "Escape" })).toBe(false);
      expect(await screen.findByRole("region", { name: "Featured title" })).toBeInTheDocument();
      expect(window.location.pathname).toBe("/player");
    } finally { agent.mockRestore(); }
  });

  it.each([false, true])("replaces related titles in the same panel (phone=%s)", async (phone) => {
    vi.stubGlobal("matchMedia", vi.fn((query: string) => ({ matches: phone && query.includes("700px"), addEventListener() {}, removeEventListener() {} })));
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const second = { ...runtime.playerLibrariesBySlug.films.items[0], titleRef: "movie:movie-2", titleId: "movie-2", titleSlug: "contact", title: "Contact" };
    runtime.playerLibrariesBySlug.films.items.push(second);
    runtime.playerLibrariesBySlug.films.totalCount = 2;
    runtime.playerTitles["films/contact"] = { ...runtime.playerTitles["films/arrival"], ...second, seasons: [] };
    runtime.loadRecommendations.mockResolvedValue({ recommendations: { requestId: "related-test", surface: "because_you_watched", label: "More Like This", items: [{ itemRef: second.titleRef, title: "Contact", kind: "movie", reasons: ["Related to Arrival"] }] } });
    runtime.loadRecommendationTarget.mockResolvedValue({ recommendationTarget: { librarySlug: "films", titleSlug: "contact" } });
    const user = userEvent.setup();
    renderApp(runtime, "/player/films");
    await user.click(await screen.findByRole("link", { name: /Arrival/ }));
    await user.click(await screen.findByRole("button", { name: "Open Contact" }));
    expect(await screen.findByRole("region", { name: "Contact details" })).toBeInTheDocument();
    expect(window.location.pathname).toBe("/player/films");
    await user.click(screen.getByRole("button", { name: "My List" }));
    expect(runtime.setUserItemFavorite).toHaveBeenCalledWith("movie:movie-2", true);
  });

  it("launches movie playback from the unified watch route and stops cleanly", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    runtime.playables["movie:movie-1"].backdropUrl = "/artwork/arrival.jpg";
    const user = userEvent.setup();

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: /Resume at/i }));

    expect(await screen.findByRole("heading", { level: 1, name: "Arrival" })).toBeInTheDocument();
    await waitFor(() =>
      expect(runtime.startPlayback).toHaveBeenCalledWith({
        decisionId: "decision:movie-1",
        startPositionMs: ARRIVAL_BOOKMARK.positionMs,
      }),
    );

    const video = document.querySelector("video");
    expect(video).toBeInTheDocument();
    // Only a transparent poster, so Android WebView does not paint its play-button image.
    expect(video?.getAttribute("poster") ?? "").toMatch(/^(data:image\/gif;base64,|$)/);

    const stopButton = await screen.findByRole("link", { name: "Back to browse" });
    await user.click(stopButton);

    await waitFor(() => expect(runtime.endPlaybackSession).toHaveBeenCalled());
    await waitFor(() => expect(window.location.pathname).toBe('/player/films/arrival'));
    expect(await screen.findByRole("heading", { level: 1, name: "Arrival" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: /Resume at/i })).toBeInTheDocument();
  });

  it("shows the logical runtime timeline for HLS playback", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "HLS_TRANSCODE",
        candidateMethods: ["HLS_TRANSCODE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: emptySubtitleTracks(),
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async (input: { decisionId: string; startPositionMs?: number | null }) => {
      const now = Date.now();
      const positionMs = input.startPositionMs ?? 0;
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:hls",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "HLS_TRANSCODE",
            state: "READY",
            positionMs,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: true,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:hls",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:hls",
            playbackSessionId: "playback:movie-1:hls",
            routeScope: "HLS",
            mediaTimeOriginMs: positionMs,
            requestedPositionMs: positionMs,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: null,
            masterManifestUrl: "/media/leases/lease:movie-1:hls/master.m3u8",
            variantManifestUrl: "/media/leases/lease:movie-1:hls/variant.m3u8",
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: emptySubtitleTracks(),
          clientStartOffsetMs: 0,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));

    await expectWatchTransportTime("0:00", "1:56:00");
  });

  it("advances the logical watch clock during HLS playback when no client offset is needed", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "HLS_TRANSCODE",
        candidateMethods: ["HLS_TRANSCODE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: emptySubtitleTracks(),
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async () => {
      const now = Date.now();
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:hls",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "HLS_TRANSCODE",
            state: "READY",
            positionMs: 0,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: true,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:hls",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:hls",
            playbackSessionId: "playback:movie-1:hls",
            routeScope: "HLS",
            mediaTimeOriginMs: 0,
            requestedPositionMs: 0,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: null,
            masterManifestUrl: "/media/leases/lease:movie-1:hls/master.m3u8",
            variantManifestUrl: "/media/leases/lease:movie-1:hls/variant.m3u8",
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: emptySubtitleTracks(),
          clientStartOffsetMs: 0,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    if (!video) {
      throw new Error("expected watch route video element");
    }

    fireEvent.play(video);
    fireEvent.playing(video);
    video.currentTime = 65;
    fireEvent.timeUpdate(video);

    await expectWatchTransportTime("1:05", "1:56:00");
  });

  it("resolves HLS manifest URLs against the current browser location", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "HLS_TRANSCODE",
        candidateMethods: ["HLS_TRANSCODE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: emptySubtitleTracks(),
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async () => {
      const now = Date.now();
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:hls",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "HLS_TRANSCODE",
            state: "READY",
            positionMs: 0,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: true,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:hls",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:hls",
            playbackSessionId: "playback:movie-1:hls",
            routeScope: "HLS",
            mediaTimeOriginMs: 0,
            requestedPositionMs: 0,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: null,
            masterManifestUrl: "/media/leases/lease:movie-1:hls/master.m3u8",
            variantManifestUrl: "/media/leases/lease:movie-1:hls/variant.m3u8",
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: emptySubtitleTracks(),
          clientStartOffsetMs: 0,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));

    await waitFor(() =>
      expect(FakeHls.lastLoadedSource).toBe(
        "http://localhost:3000/media/leases/lease:movie-1:hls/master.m3u8",
      ),
    );
  });

  it("does not recreate the HLS session when recovery clears the pending client offset", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "HLS_TRANSCODE",
        candidateMethods: ["HLS_TRANSCODE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: emptySubtitleTracks(),
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async () => {
      const now = Date.now();
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:hls",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "HLS_TRANSCODE",
            state: "READY",
            positionMs: 0,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: true,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:hls",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:hls",
            playbackSessionId: "playback:movie-1:hls",
            routeScope: "HLS",
            mediaTimeOriginMs: 0,
            requestedPositionMs: 0,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: null,
            masterManifestUrl: "/media/leases/lease:movie-1:hls/master.m3u8",
            variantManifestUrl: "/media/leases/lease:movie-1:hls/variant.m3u8",
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: emptySubtitleTracks(),
          clientStartOffsetMs: 5_000,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));

    await waitFor(() => expect(FakeHls.loadSourceCallCount).toBe(1));
    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());

    const video = document.querySelector("video") as HTMLVideoElement | null;
    if (!video) {
      throw new Error("expected watch route video element");
    }

    fireEvent.play(video);
    fireEvent.playing(video);
    video.currentTime = 5;
    fireEvent.timeUpdate(video);

    await waitFor(() => expect(runtime.bridgeHlsRecovered).toHaveBeenCalled());
    await waitFor(() => expect(runtime.playbackControllerSnapshot().pendingClientOffsetMs).toBeNull());
    expect(FakeHls.loadSourceCallCount).toBe(1);
  });

  it("retains chapter navigation through the keyboard shortcut", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: /Play from beginning/i }));

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    expect(video).not.toBeNull();

    await user.keyboard("{PageDown}");

    await expectWatchTransportTime("30:00", "1:56:00");
    expect(video?.currentTime).toBeCloseTo(1800, 0);
  });

  it("changes playback speed from the keyboard and in settings", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: /Resume at/i }));

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    expect(video).not.toBeNull();
    await user.keyboard(">>");
    expect(video?.playbackRate).toBe(1.5);
    await user.click(screen.getByLabelText("Playback settings"));
    expect(screen.getByLabelText("Playback speed")).toHaveValue("1.5");
    await user.selectOptions(screen.getByLabelText("Playback speed"), "1");
    expect(video?.playbackRate).toBe(1);
  });

  it("keeps the controls up while subtitles are being chosen", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    const subtitleTrack: PlaybackSubtitleTrackOption = {
      streamIndex: 1,
      codec: "webvtt",
      language: "en",
      isDefault: false,
      isForced: false,
      isSdh: false,
      title: "English",
      deliveryKind: "SIDECAR",
      status: "READY",
      renderMode: "NATIVE_TEXT",
      switchPolicy: "SEAMLESS",
      requiresTranscode: false,
      deliveryUrl: "/media/subtitles/english.vtt",
    };

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "DIRECT_FILE",
        candidateMethods: ["DIRECT_FILE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: [subtitleTrack],
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async (input: { decisionId: string; startPositionMs?: number | null }) => {
      const now = Date.now();
      const positionMs = input.startPositionMs ?? 0;
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:subs",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "DIRECT_FILE",
            state: "READY",
            positionMs,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: false,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:subs",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:subs",
            playbackSessionId: "playback:movie-1:subs",
            routeScope: "FILE",
            mediaTimeOriginMs: positionMs,
            requestedPositionMs: positionMs,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: "/media/leases/lease:movie-1:subs/file.mp4",
            masterManifestUrl: null,
            variantManifestUrl: null,
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: [subtitleTrack],
          clientStartOffsetMs: 0,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: /Resume at/i }));

    const opener = await screen.findByRole("button", { name: "Audio and subtitles" });
    await user.click(opener);
    await user.click(screen.getByRole("radio", { name: "English" }));

    await waitFor(() => expect(runtime.setSubtitleTrack).toHaveBeenCalledWith(1));
    expect(runtime.setChromePinned).toHaveBeenLastCalledWith(true);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Audio and subtitles" })).not.toBeInTheDocument();
    await waitFor(() => expect(opener).toHaveFocus());
    // Focus is back on the button, but Space pauses instead of opening the menu again.
    const pausedBefore = runtime.playbackControllerSnapshot().paused;
    await user.keyboard(" ");
    expect(screen.queryByRole("dialog", { name: "Audio and subtitles" })).not.toBeInTheDocument();
    expect(runtime.playbackControllerSnapshot().paused).toBe(!pausedBefore);
    await user.keyboard(" ");
    await user.click(document.querySelector("video")!);
    await waitFor(() => expect(runtime.setChromePinned).toHaveBeenLastCalledWith(false));
  });

  it("shows a next-up overlay for eligible episode playback near the end", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player/watch/episode:episode-1");

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    if (!video) {
      throw new Error("expected watch route video element");
    }

    fireEvent.play(video);
    fireEvent.playing(video);
    video.currentTime = 3_590;
    fireEvent.timeUpdate(video);

    expect(await screen.findByText("Wheel of Fire")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Play S1 EP2" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Autoplay on/i })).toBeInTheDocument();
  });

  it("cancels autoplay for the current episode without hiding the next-up CTA", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player/watch/episode:episode-1");

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    if (!video) {
      throw new Error("expected watch route video element");
    }

    fireEvent.play(video);
    fireEvent.playing(video);
    fireEvent.ended(video);

    expect(await screen.findByText("Playing next in 5s")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel autoplay" }));

    expect(runtime.dismissNextUpForCurrentPlayable).toHaveBeenCalled();
    expect(await screen.findByText("Autoplay canceled for this episode.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Play S1 EP2" })).toBeInTheDocument();
  });

  it("resets a canceled next-up overlay after seeking back out of the final stretch", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player/watch/episode:episode-1");

    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    const video = document.querySelector("video") as HTMLVideoElement | null;
    if (!video) {
      throw new Error("expected watch route video element");
    }

    fireEvent.play(video);
    fireEvent.playing(video);
    fireEvent.ended(video);
    await user.click(screen.getByRole("button", { name: "Cancel autoplay" }));

    video.currentTime = 3_400;
    fireEvent.timeUpdate(video);
    await waitFor(() =>
      expect(screen.queryByText("Autoplay canceled for this episode.")).not.toBeInTheDocument(),
    );

    video.currentTime = 3_595;
    fireEvent.timeUpdate(video);
    expect(await screen.findByText("Wheel of Fire")).toBeInTheDocument();
    expect(screen.queryByText("Autoplay canceled for this episode.")).not.toBeInTheDocument();
  });

  it("replaces the watch route when autoplay advances to the next episode", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player/watch/episode:episode-1");

    await screen.findByRole("heading", { level: 1, name: "Station Eleven" });
    runtime.setPlaybackControllerState({
      nextUpEntry: NEXT_UP_ENTRY,
      nextUpVisible: true,
      nextUpCountdownMs: 0,
      autoplayNextEnabled: true,
      autoplayNextCanceled: false,
    });

    await screen.findByRole("heading", { level: 1, name: "Station Eleven" });
    await waitFor(() =>
      expect(window.location.pathname).toBe("/player/watch/episode%3Aepisode-2"),
    );
    expect(runtime.playNextPlayable).toHaveBeenCalled();
    expect(runtime.stopPlayback).not.toHaveBeenCalled();
    expect(runtime.playbackControllerSnapshot().playback?.session.id).toBe("playback:episode-2");
    expect(runtime.loadWatch.mock.calls.map(([ref]) => ref)).toEqual(["episode:episode-1", "episode:episode-2"]);
  });

  it("goes from one playlist entry to the next and keeps its place in the address", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    const entry = (itemId: string, playableRef: string, title: string) => ({
      itemId, playableRef, title, kind: "MOVIE", episodeTitle: null, subtitle: null, posterUrl: null, librarySlug: "films", titleSlug: itemId, seasonSlug: null,
    });
    runtime.loadSavedList.mockResolvedValue({ playlist: {
      id: "p1", name: "Tonight", titles: [entry("m", "movie:movie-1", "Arrival"), entry("e", "episode:episode-2", "Hawk")],
      items: [{ id: "one", itemId: "m" }, { id: "two", itemId: "e" }],
    } });
    renderApp(runtime, "/player/watch/movie:movie-1?playlist=p1&entry=one");

    await screen.findByRole("heading", { level: 1, name: "Arrival" });
    await waitFor(() => expect(screen.getByRole("button", { name: "Next title" })).toBeEnabled());
    expect(screen.getByRole("button", { name: "Previous title" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Next title" }));
    await waitFor(() => expect(window.location.pathname + window.location.search)
      .toBe("/player/watch/episode%3Aepisode-2?playlist=p1&entry=two"));
    await waitFor(() => expect(screen.getByRole("button", { name: "Next title" })).toBeDisabled());
    await user.click(screen.getByRole("button", { name: "Previous title" }));
    await waitFor(() => expect(window.location.search).toBe("?playlist=p1&entry=one"));
  });

  it("never shows next-up autoplay UI for movie playback", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player/watch/movie:movie-1");

    await screen.findByRole("heading", { level: 1, name: "Arrival" });
    expect(screen.queryByText("Hawk from a Handsaw")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Autoplay on/i })).not.toBeInTheDocument();
  });

  it.each(["desktop", "TV"])("routes %s keyboard transport shortcuts through the HLS seek flow", async (device) => {
    if (device === "TV") vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.playbackDecision = vi.fn(async (input: { mediaId: string }) => ({
      playbackDecision: {
        id: `decision:${input.mediaId}`,
        mediaId: input.mediaId,
        recommendedMethod: "HLS_TRANSCODE",
        candidateMethods: ["HLS_TRANSCODE"],
        reasonCodes: [],
        mediaSource: {
          mediaSourceId: `source:${input.mediaId}`,
          displayName: "Arrival",
        },
        transcodePlanSummary: null,
        audioTracks: emptyAudioTracks(),
        audioTrackSwitchPolicy: "RESTART_PLAYBACK",
        subtitleTracks: emptySubtitleTracks(),
      } satisfies PlaybackDecision,
    }));

    runtime.startPlayback = vi.fn(async () => {
      const now = Date.now();
      return {
        startPlayback: {
          session: {
            id: "playback:movie-1:hls",
            authSessionId: "session-1",
            userId: "user-1",
            deviceId: "device-1",
            itemKind: "MOVIE",
            itemId: "movie-1",
            mediaSourceId: "source:movie-1",
            selectedMethod: "HLS_TRANSCODE",
            state: "READY",
            positionMs: 0,
            runtimeMs: ARRIVAL_BOOKMARK.runtimeMs,
            selectedAudioTrackIndex: null,
            selectedSubtitleTrackIndex: null,
            startedAtMs: now,
            updatedAtMs: now,
            lastActivityAtMs: now,
            stoppedAtMs: null,
            workerAttached: true,
            terminalFailureSummary: null,
            activeLeaseId: "lease:movie-1:hls",
            activeLeaseExpiresAtMs: now + 900_000,
          },
          lease: {
            id: "lease:movie-1:hls",
            playbackSessionId: "playback:movie-1:hls",
            routeScope: "HLS",
            mediaTimeOriginMs: 0,
            requestedPositionMs: 0,
            createdAtMs: now,
            lastAccessedAtMs: now,
            expiresAtMs: now + 900_000,
          },
          delivery: {
            fileUrl: null,
            masterManifestUrl: "/media/leases/lease:movie-1:hls/master.m3u8",
            variantManifestUrl: "/media/leases/lease:movie-1:hls/variant.m3u8",
          },
          audioTracks: emptyAudioTracks(),
          audioTrackSwitchPolicy: "RESTART_PLAYBACK",
          subtitleTracks: emptySubtitleTracks(),
          clientStartOffsetMs: 0,
          bookmarkPositionMs: null,
          seekAlignment: null,
        } satisfies PlaybackStartPayload,
      };
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));
    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    await expectWatchTransportTime("0:00", "1:56:00");
    if (device === "TV") {
      act(() => runtime.hideChrome());
      fireEvent.keyDown(document.body, { key: "ArrowRight" });
      fireEvent.keyDown(document.body, { key: "ArrowRight", repeat: true });
      fireEvent.keyDown(document.body, { key: "ArrowRight", repeat: true });
    } else {
      fireEvent.keyDown(window, { key: "l" });
    }

    await waitFor(() =>
      expect(runtime.seekPlaybackSession).toHaveBeenCalledWith({
        playbackSessionId: "playback:movie-1:hls",
        positionMs: 30_000,
      }),
    );
  });

  it("handles hidden OK, directional focus, seek preview and layered Back on a TV remote", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");
    await screen.findByRole("heading", { level: 1, name: "Arrival" });
    const stage = document.querySelector<HTMLElement>(".watch-stage")!;
    const press = (key: string, repeat = false) => fireEvent.keyDown(document.activeElement!, { key, repeat });
    act(() => runtime.setPlaybackControllerState({ chromeVisible: false, phase: "playing", logicalPositionMs: 35_000 }));
    expect(stage).toHaveClass("chrome-hidden");
    for (const label of ["Volume", "Mute", "Fullscreen", "Back to browse", "Rewind 10 seconds", "Forward 10 seconds"]) {
      expect(screen.queryByLabelText(label)).toBeNull();
    }
    press("Enter");
    press("Enter", true);
    fireEvent.keyUp(document.activeElement!, { key: "Enter" });
    expect(runtime.togglePause).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Resume playback" })).toHaveFocus();
    press("Escape");
    expect(stage).toHaveClass("chrome-hidden");
    press("ArrowUp");
    const rail = screen.getByRole("slider", { name: "Playback timeline" });
    expect(rail).toHaveFocus();
    press("ArrowLeft");
    expect(rail).toHaveAttribute("aria-valuenow", "25000");
    expect(runtime.seekTo).not.toHaveBeenCalled();
    press("Escape");
    expect(rail).toHaveAttribute("aria-valuenow", "35000");
    press("Escape");
    press("ArrowRight");
    expect(rail).toHaveFocus();
    press("ArrowRight", true);
    expect(rail).toHaveAttribute("aria-valuenow", "55000");
    press("Enter");
    expect(runtime.seekTo).toHaveBeenCalledExactlyOnceWith(55_000);
    press("Escape");
    press("ArrowDown");
    expect(screen.getByRole("button", { name: "Resume playback" })).toHaveFocus();
    press("ArrowRight");
    const settings = screen.getByLabelText("Playback settings");
    expect(settings).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(settings.closest("details")).toHaveAttribute("open"));
    expect(settings.closest("details")).toContainElement(document.activeElement as HTMLElement);
    expect(screen.getByLabelText("Playback speed")).toBeInTheDocument();
    expect(screen.getByText("Restart from beginning")).toBeInTheDocument();
    const lastSetting = screen.getByText("Debug options");
    act(() => lastSetting.focus());
    press("ArrowDown");
    expect(lastSetting).toHaveFocus();
    const firstSetting = screen.getByText("Restart from beginning");
    act(() => firstSetting.focus());
    press("ArrowUp");
    expect(firstSetting).toHaveFocus();
    press("Escape");
    expect(settings).toHaveFocus();
    expect(settings.closest("details")).not.toHaveAttribute("open");
    press("Escape");
    expect(stage).toHaveClass("chrome-hidden");
    expect(runtime.stopPlayback).not.toHaveBeenCalled();
    press("Escape");
    await waitFor(() => expect(window.location.pathname).toBe("/player/films/arrival"));
  });

  it("keeps remote hardware commands independent of focus and hides idle playing controls after four seconds", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");
    await screen.findByRole("button", { name: "Pause playback" });
    vi.useFakeTimers();
    try {
      const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
      act(() => runtime.hideChrome());
      press("ArrowDown");
      for (let second = 1; second <= 3; second++) {
        act(() => vi.advanceTimersByTime(1000));
        act(() => runtime.setPlaybackControllerState({ logicalPositionMs: second * 1000, chromePinned: true, chromeVisible: true }));
      }
      act(() => vi.advanceTimersByTime(900));
      expect(screen.getByRole("button", { name: "Pause playback" })).toHaveFocus();
      act(() => vi.advanceTimersByTime(101));
      expect(document.querySelector(".watch-stage")).toHaveClass("chrome-hidden");
      press("MediaFastForward");
      expect(screen.getByRole("slider")).toHaveFocus();
      fireEvent.keyUp(document.activeElement!, { key: "MediaFastForward" });
      await act(async () => vi.advanceTimersByTime(251));
      expect(runtime.seekTo).toHaveBeenCalledExactlyOnceWith(13_000);
      press("MediaPause");
      act(() => vi.advanceTimersByTime(4500));
      expect(screen.getByRole("button", { name: "Resume playback" })).toBeInTheDocument();
      press("MediaPause");
      expect(runtime.togglePause).toHaveBeenCalledTimes(1);
      press("MediaRewind");
      press("Enter");
      expect(runtime.seekTo).toHaveBeenLastCalledWith(3000);
    } finally { vi.useRealTimers(); }
  });

  it("returns from TV playback to the launch entry without duplicating the details route", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/films");
    await user.click(await screen.findByRole("link", { name: /Arrival/ }));
    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));
    await screen.findByRole("button", { name: "Pause playback" });

    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    const play = await screen.findByRole("link", { name: "Play from beginning" });
    expect(window.location.pathname).toBe("/player/films/arrival");
    fireEvent.keyDown(play, { key: "Escape" });
    await waitFor(() => expect(window.location.pathname).toBe("/player/films"));
    expect(runtime.startPlayback).toHaveBeenCalledTimes(1);
  });

  it("restores the focused Search result after resuming playback and going Back twice on TV", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const { playerLibrary } = await runtime.loadPlayerLibrary("films");
    Object.assign(runtime, { loadPlayerSearch: vi.fn(async () => ({
      playerSearch: { totalCount: 1, libraries: [{ ...playerLibrary, totalCount: 1 }] },
    })) });
    const user = userEvent.setup();
    renderApp(runtime, "/player/discover?q=arrival");
    const result = await screen.findByRole("link", { name: /Arrival/ });
    result.focus();
    await user.keyboard("{Enter}");
    await user.click(await screen.findByRole("link", { name: /Resume at/i }));
    await screen.findByRole("button", { name: "Pause playback" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    const resume = await screen.findByRole("link", { name: /Resume at/i });
    await waitFor(() => expect(resume).toHaveFocus());
    fireEvent.keyDown(resume, { key: "Escape" });
    const restoredResult = await screen.findByRole("link", { name: /Arrival/ });
    await waitFor(() => expect(restoredResult).toHaveFocus());
    expect(window.location.search).toBe("?q=arrival");
  });

  it("offers central playback and ten-second seeking below the episode header", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/watch/episode:episode-1");
    expect(await screen.findByRole("heading", { name: "Station Eleven", level: 1 })).toBeVisible();
    expect(screen.getByText("Wheel of Fire")).toBeVisible();
    expect(screen.getByText("Season 1 / Episode 1")).toBeVisible();
    expect(screen.getByRole("link", { name: "Back to browse" }).textContent).toBe("");
    expect(screen.queryByText(/NOW PLAYING/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Stop" })).not.toBeInTheDocument();
    expect(document.querySelector(".watch-center-transport")).not.toBeNull();
    await user.click(await screen.findByRole("button", { name: "Pause playback" }));
    await user.click(await screen.findByRole("button", { name: "Resume playback" }));
    const start = runtime.playbackControllerSnapshot().logicalPositionMs;
    // Three quick skips preview on the timeline and become one seek.
    for (let press = 0; press < 3; press += 1) await user.click(screen.getByRole("button", { name: "Forward 10 seconds" }));
    expect(runtime.beginScrub).toHaveBeenLastCalledWith(start + 30_000);
    expect(runtime.seekTo).not.toHaveBeenCalled();
    await waitFor(() => expect(runtime.commitScrub).toHaveBeenCalledTimes(1));
    expect(runtime.seekTo).toHaveBeenCalledTimes(1);
    expect(runtime.seekTo).toHaveBeenCalledWith(start + 30_000);
  });

  it("negotiates quality and leaves a failed selection unchanged", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/watch/movie:movie-1");
    await user.click(await screen.findByLabelText("Playback settings"));
    const quality = screen.getByLabelText("Playback quality");
    await user.selectOptions(quality, "720");
    expect(runtime.setPlaybackQuality).toHaveBeenCalledWith("720");
    expect(quality).toHaveValue("720");
    runtime.setPlaybackQuality.mockRejectedValueOnce(new Error("Direct play unavailable"));
    await user.selectOptions(quality, "direct");
    expect(await screen.findByRole("alert")).toHaveTextContent("Direct play unavailable");
    expect(quality).toHaveValue("720");
    expect(runtime.stopPlayback).not.toHaveBeenCalled();
  });

  it("offers live diagnostics and TV controls only when enabled", async () => {
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/watch/movie:movie-1");
    await user.click(await screen.findByLabelText("Playback settings"));
    await user.click(screen.getByText("Debug options"));
    await user.click(screen.getByLabelText("Show playback statistics"));
    expect(screen.getByLabelText("Playback statistics")).toHaveTextContent("DIRECT_FILE");
    await user.click(screen.getByLabelText("TV controls"));
    expect(document.querySelector(".watch-lower-transport")).toBeNull();
    expect(document.querySelector(".watch-center-transport")).toBeNull();
    expect(document.querySelector(".watch-tv-transport")).not.toBeNull();
    expect(screen.getAllByRole("button", { name: "Pause playback" })).toHaveLength(1);
  });

  it("launches episode playback from the season page into the same watch surface", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    renderApp(runtime, "/player/shows/station-eleven/season/season-1");

    await user.click(await screen.findByRole("link", { name: /^Resume$/ }));

    expect(await screen.findByRole("heading", { level: 1, name: "Station Eleven" })).toBeInTheDocument();
    await waitFor(() =>
      expect(runtime.startPlayback).toHaveBeenCalledWith({
        decisionId: "decision:episode-1",
        startPositionMs: WHEEL_OF_FIRE_BOOKMARK.positionMs,
      }),
    );
  });

  it("derives the playback profile from browser media support", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((mimeType: string) => {
      if (mimeType.includes("audio/mpeg")) {
        return "probably";
      }
      return "";
    });

    renderApp(runtime, "/player/films/arrival");

    await user.click(await screen.findByRole("link", { name: /Resume at/i }));

    await waitFor(() => expect(runtime.playbackDecision).toHaveBeenCalled());
    const profile = runtime.playbackDecision.mock.calls.at(-1)?.[0]
      ?.playbackProfile as PlaybackProfile;

    expect(profile.supportedDirectPlayContainers).toEqual([]);
    expect(profile.supportedVideoCodecs).toEqual([]);
    expect(profile.supportedAudioCodecs).toEqual([{ codec: "mp3", maxChannels: 2 }]);
    expect(profile.supportsNativeHls).toBe(false);
    expect(profile.supportsManagedHls).toBe(false);
    expect(profile.supportsHlsFmp4).toBe(false);
  });

  it("does not auto-relaunch a play-from-beginning watch after stop refreshes bookmark state", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();

    runtime.endPlaybackSession = vi.fn(async (input: { playbackSessionId: string; positionMs: number }) => {
      runtime.playables["movie:movie-1"] = {
        ...runtime.playables["movie:movie-1"],
        bookmark: {
          ...ARRIVAL_BOOKMARK,
          positionMs: input.positionMs,
          updatedAtMs: Date.now(),
          resumable: true,
        },
      };
      (runtime as unknown as { connection: ConnectionSnapshot }).connection = {
        ...runtime.connectionSnapshot(),
        invalidated_scopes: ["playback_bookmark:movie-1"],
      };
      (runtime as unknown as { emit: (kind: RuntimeEvent["kind"]) => void }).emit(
        "data_invalidated",
      );
      return { endPlaybackSession: true };
    });

    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");

    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledTimes(1));
    const video = document.querySelector("video") as HTMLVideoElement | null;
    expect(video).not.toBeNull();
    if (video) {
      video.currentTime = 65;
    }

    await user.click(await screen.findByRole("link", { name: "Back to browse" }));

    await waitFor(() => expect(runtime.endPlaybackSession).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("heading", { level: 1, name: "Arrival" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: /Resume at/i })).toBeInTheDocument();
    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledTimes(1));
  });

  it("starts a new session when the viewer explicitly reopens the same stopped movie", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    const user = userEvent.setup();
    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");
    await user.click(await screen.findByRole("link", { name: "Back to browse" }));
    await waitFor(() => expect(runtime.playbackControllerSnapshot().phase).toBe("stopped"));
    await user.click(await screen.findByRole("link", { name: "Play from beginning" }));
    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledTimes(2));
    expect(runtime.playbackControllerSnapshot().playback?.session.itemId).toBe("movie-1");
  });

  it("returns to browse after an explicit stop on a mounted watch without reopening the session", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");
    await screen.findByRole("button", { name: "Pause playback" });
    await act(async () => { await runtime.stopPlayback(); });
    await waitFor(() => expect(window.location.pathname).toBe("/player/films/arrival"));
    expect(runtime.startPlayback).toHaveBeenCalledTimes(1);
  });

  it("does not queue a second watch load while the first watch load is still starting", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    let resolveLoad: (value: PlaybackControllerSnapshot) => void = () => { throw new Error("loadWatch was not started"); };
    runtime.loadWatch = vi.fn(
      async (playableRef: string, _startMode: "resume" | "beginning") =>
        await new Promise<PlaybackControllerSnapshot>((resolve) => {
          runtime.setPlaybackControllerState({
            playable: runtime.playables[playableRef] ?? null,
            playback: null,
            phase: "starting",
          });
          resolveLoad = resolve;
        }),
    );

    renderApp(runtime, "/player/watch/movie:movie-1");

    await waitFor(() => expect(runtime.loadWatch).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => window.setTimeout(resolve, 0));
    expect(runtime.loadWatch).toHaveBeenCalledTimes(1);

    resolveLoad?.(runtime.playbackControllerSnapshot());
  });

  it("offers a focused retry when starting failed after the controller published its playable", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();
    runtime.loadWatch.mockImplementationOnce(async ref => {
      runtime.setPlaybackControllerState({ playable: runtime.playables[ref], phase: "starting", playback: null });
      throw new Error("Stream unavailable");
    });
    renderApp(runtime, "/player/watch/movie:movie-1");
    const retry = await screen.findByRole("button", { name: "Retry playback" });
    expect(retry).toHaveFocus();
    expect(document.querySelector("video")).toBeNull();
    await userEvent.setup().keyboard("{Enter}");
    await screen.findByRole("button", { name: "Pause playback" });
    expect(runtime.loadWatch).toHaveBeenCalledTimes(2);
  });

  it("keeps the transport chrome visible during a normal seek without swapping in a seeking status pill", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");

    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledTimes(1));
    await runtime.seekRelative(30_000);

    expect(screen.queryByText("Seeking…")).not.toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Forward 10 seconds" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Rewind 10 seconds" })).toBeVisible();
  });

  it("keeps the lower transport visible while playback is starting without showing a startup status pill", async () => {
    const runtime = new MockRuntime();
    runtime.restoreAuthenticated();

    renderApp(runtime, "/player/watch/movie:movie-1?from=beginning");

    await waitFor(() => expect(runtime.startPlayback).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("button", { name: "Pause playback" })).toBeVisible();
    expect(screen.queryByText("Starting…")).not.toBeInTheDocument();
    expect(screen.queryByText("Starting stream…")).not.toBeInTheDocument();
  });
});

describe("Android TV remote", () => {
  const TV_AGENT = "Mozilla/5.0 (Linux; Android 12; BRAVIA 4K) AppleWebKit/537.36 Chrome/120.0 Safari/537.36 Android TV";
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); window.sessionStorage.clear(); });

  async function renderTelevisionWatch() {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(TV_AGENT);
    const runtime = new MockRuntime(); runtime.restoreAuthenticated();
    renderApp(runtime, "/player/watch/movie:movie-1");
    const playPause = await screen.findByRole("button", { name: "Pause playback" });
    const stage = document.querySelector<HTMLElement>(".watch-stage.watch-tv")!;
    return { runtime, playPause, stage };
  }

  it("pauses and focuses Play/Pause when OK is pressed on the picture", async () => {
    const { runtime, playPause, stage } = await renderTelevisionWatch();
    stage.focus();
    fireEvent.keyDown(stage, { key: "Enter" });
    expect(runtime.togglePause).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(playPause).toHaveFocus());
    expect(await screen.findByRole("button", { name: "Resume playback" })).toBe(playPause);
  });

  it("seeks in ten-second steps and commits shortly after the remote is released", async () => {
    const { runtime, stage } = await renderTelevisionWatch();
    const from = runtime.playbackControllerSnapshot().logicalPositionMs;
    act(() => { runtime.hideChrome(); });
    stage.focus();
    fireEvent.keyDown(stage, { key: "ArrowRight" });
    fireEvent.keyDown(document.activeElement ?? stage, { key: "ArrowRight", repeat: true });
    expect(runtime.seekTo).not.toHaveBeenCalled();
    fireEvent.keyUp(document.activeElement ?? stage, { key: "ArrowRight" });
    await waitFor(() => expect(runtime.seekTo).toHaveBeenCalledTimes(1), { timeout: 1000 });
    expect(runtime.seekTo).toHaveBeenCalledWith(from + 20_000);
  });

  it("cancels a seek with Back instead of leaving playback", async () => {
    const { runtime, stage } = await renderTelevisionWatch();
    act(() => { runtime.hideChrome(); });
    stage.focus();
    fireEvent.keyDown(stage, { key: "ArrowLeft" });
    fireEvent.keyDown(document.activeElement ?? stage, { key: "Escape" });
    await new Promise(resolve => setTimeout(resolve, 500));
    expect(runtime.seekTo).not.toHaveBeenCalled();
    expect(window.location.pathname).toMatch(/^\/player\/watch\//);
    expect(document.documentElement.dataset.voltBackHandled).toBe("true");
  });

  it("opens playback settings over the video and returns focus to its button on Back", async () => {
    const { runtime, stage } = await renderTelevisionWatch();
    const summary = screen.getByLabelText("Playback settings");
    const menu = summary.closest("details")!;
    fireEvent.click(summary);
    await waitFor(() => expect(menu).toHaveAttribute("open"));
    expect(runtime.togglePause).not.toHaveBeenCalled();
    fireEvent.keyDown(document.activeElement ?? stage, { key: "Escape" });
    await waitFor(() => expect(menu).not.toHaveAttribute("open"));
    expect(summary).toHaveFocus();
    expect(window.location.pathname).toMatch(/^\/player\/watch\//);
  });

  it("hides the controls on Back, then leaves playback on the next Back", async () => {
    const { runtime, stage } = await renderTelevisionWatch();
    runtime.showChrome();
    stage.focus();
    fireEvent.keyDown(stage, { key: "Escape" });
    expect(window.location.pathname).toMatch(/^\/player\/watch\//);
    fireEvent.keyDown(stage, { key: "Escape" });
    await waitFor(() => expect(window.location.pathname).not.toMatch(/^\/player\/watch\//));
  });
});
