import { episodeWords } from "./server-words";
import { CARD_DETAILS_HINT } from "./card-remote";
import { BackLink, BrowseHistory, useBrowseState } from "./browse-history";
import { usePageTitle } from "./page-title";
import chargedPlay from "../../../../resources/brand/volt-mark.svg";
import { SyncPlayNavigator, useSyncPlayFollower, WatchTogetherPanel } from "./sync-play";
import { playlistWatchRoute, usePlaylistQueue, type PlaylistQueue } from "./player/playlist";
import { SkipSegmentButton, activeSkippableSegment, chapterSegments, useMediaSegments } from "./skip-segments";
import { RemoteSubtitleSearch } from "./remote-subtitles";
import { LinkDevicePage, QUICK_CONNECT_ROUTE } from "./auth/quick-connect";
import { MusicPage } from "./music-page";
import { PageNotFound } from "./not-found";
import { AudiobookBar, AudiobookProvider } from "./books/audiobook-player";
import { BookPage, BooksPage, StartedBooks } from "./books/books-page";
import { BookReader } from "./books/reader";
import { InfiniteLoader, YouTubeShelf } from "./library-extras";
import { LibraryBrowser, LibraryVideoLinks } from "./library-browser";
import { InboxProvider, useInbox } from "./notifications/inbox";
import { PLUGIN_PAGE_ROUTE, PlayerPluginPage, usePlayerPluginPages } from "./plugins";
import { NOTIFICATIONS_ROUTE, NotificationsBell, NotificationsPage, OPEN_ROUTE, OpenTitlePage } from "./notifications/page";
import { GuideReminderAlerts } from "./guide-reminders";
import {LiveTvRoute, useLiveTvEnabled} from "./live-tv";
import { ADDONS_ROUTE, AddonHomeShelves, AddonRoute } from "./addons";
import { HistoryButtons, MainNavigation, QuickSearch, useScrolled, type MainNavItem } from "./desktop-nav";
import { usePlaybackProgressSaver } from "./playback-progress";
import { isTelevisionBackKey, markTelevisionBackHandled } from "./device";
import { TelevisionAppSupport } from "./television-app";
import { TrailerButton } from "./trailer";
import { episodePlayback, resolveTitlePlayback, titlePlayback } from "./tv-browse-playback";
import { useGamepadNavigation } from "./remote-input";
import { useTvSeek } from "./tv-seek";
import { SeekThumbnail } from "./seek-preview";
import { BrowseContentFocus, BrowseNavigationSupport, directionalTarget, focusBrowseContent } from "./navigation";
import {
  CSSProperties,
  FormEvent,
  MouseEvent as ReactMouseEvent,
  ReactNode,
  startTransition,
  useCallback,
  useEffect,
  useLayoutEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  BrowserRouter,
  Link,
  Navigate,
  Route,
  Routes,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";

import {
  AuthSnapshot,
  ConnectionSnapshot,
  ContinueWatchingEntry,
  PlaybackBookmark,
  PlaybackControllerSnapshot,
  PlayerChapter,
  PlayerHome,
  PlayerLibrary,
  PlayerLibraryPage,
  PlayerNextUpEntry,
  PlaybackAudioTrackOption,
  PlaybackSubtitleTrackOption,
  PlayerPlayable,
  PlayerSeasonDetail,
  PlayerShellSnapshot,
  PlayerTitleDetail,
  RuntimeEvent,
  VoltRuntimeLike,
  createVoltRuntime,
  invalidatesBrowse,
} from "./runtime/module";
import {
  firstAllowedAdminRoute,
  DEFAULT_AUTH,
  DEFAULT_CONNECTION,
  DEFAULT_PLAYER_SHELL,
  PLAYER_HOME_ROUTE,
  PLAYER_ROOT_ROUTE,
  PLAYER_SIGN_IN_ROUTE,
  SINGLE_SIGN_ON_ROUTE,
  PLAYER_WATCH_ROUTE,
  formatRuntime,
  normalizeAuthSnapshot,
  normalizeConnectionSnapshot,
  normalizePlayerShellSnapshot,
  playerLibraryRoute,
  playerSeasonRoute,
  playerTitleRoute,
  playerWatchRoute,
  resolveBrowserEndpoint,
  subtitleTrackLabel,
  subtitleTrackLanguage,
  isBooksLibrary,
  isMusicLibrary,
  t, locale, plural,
} from "@volt/web-foundation";
import { pluginPageRoute, useLanguage, useSavedLanguage, rich } from "@volt/web-ui";
import { episodePlayLabel, numberedPlayLabel } from "./episode-label";
import { ArtworkAccessToken, BrowseArtwork, BrowseIcon, BrowseShelf, useArtworkUrl } from "./browse";
import { BrowseSkeleton } from "./loading";
import { PERSON_ROUTE, PersonPage } from "./people";
import { episodeItemRef, RatingButton, WatchedButton } from "./title-actions";
import { ExpandableTitles, TitleFacts, TitleIdentity, TitlePreview, type BrowseSelection, type RichTitle } from "./title-preview";
import { DiscoveryShelves, DiscoveryTypePage, reportInteraction } from "./recommendations";
import { AddToButton, COLLECTION_ROUTE, COLLECTIONS_ROUTE, CollectionsPage, PLAYLIST_ROUTE, SavedListPage } from "./saved-lists";
import voltMark from "../../../packages/web-ui/assets/volt-transparent.png";
import { useWatchMediaBridge } from "./watch-media-bridge";
import { toggleVideoFullscreen, type WebkitVideo } from "./native-playback";
import { episodeCoordinates, isTelevision, PlayerIcon, PlayerTitleIdentity } from "./player-controls";
import { DiscoverPage } from "./discover-page";
import { DownloadButton } from "./download-button";
import { downloadsBridge, useDownloadsSync } from "./downloads";
import { automaticQuality, clearAutomaticQuality, lowerStep, startingQuality, useAdaptiveQuality } from "./player/adaptive-quality";
import { useVideoGestures } from "./player/gestures";
import { formatPlaybackClock, languageKey, languageName } from "./player/labels";
import { useMediaSession } from "./player/media-session";
import { ChaptersPanel, EpisodesPanel, ShortcutsPanel, TracksPanel, type PlayerPanel } from "./player/panels";
import { subtitleOffsetKey, trackPreferences, usePlayerPreferences, usePlayerPreferencesSync, withSubtitleOffset } from "./player/preferences";
import { PlaybackProblem } from "./player/problem";
import { PlayerToast, useSleepTimer, useStoredVolume, usePlayerToast, usePictureInPicture, sleepTimerFor, type SleepTimer } from "./player/surface-hooks";
import { SubtitleLayer } from "./player/subtitles";
import { CastButton, useAirPlay } from "./remote/device-picker";
import { remote, type RemoteTarget } from "./remote/remote-client";
import { REMOTE_ROUTE, RemoteBar, RemoteGate, RemotePage } from "./remote/remote-control";
import { RemoteReceiver, useRemotePlayer } from "./remote/remote-receiver";
import { SettingsPage, initialQuality } from "./settings-page";
import { AuthFlow } from "./auth/auth-flow";
import { ACCOUNT_LINK_ROUTE, AccountLinkPage } from "./auth/account-link";
import { SingleSignOnPage } from "./auth/single-sign-on";
import { readActiveAccount, writeActiveAccount } from "./auth/session";

type AppRuntimeState = {
  runtime: VoltRuntimeLike | null;
  ready: boolean;
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
  playerShell: PlayerShellSnapshot;
};

type RuntimeFactory = (endpoint: string) => Promise<VoltRuntimeLike>;
type WatchLaunchState = {
  autostart?: boolean;
  startMode?: "resume" | "beginning";
  launchToken?: string;
};

function watchLaunchState(startMode: "resume" | "beginning"): WatchLaunchState {
  return {
    autostart: true,
    startMode,
    launchToken: generateWatchLaunchToken(),
  };
}

const CONSUMED_WATCH_LAUNCH_TOKEN_KEY = "volt.player.watch.consumedLaunchToken";
const WATCH_STOP_COOLDOWN_UNTIL_MS_KEY = "volt.player.watch.stopCooldownUntilMs";
const SHORT_REWIND_MS = 10_000;
const SHORT_FORWARD_MS = 10_000;
const LONG_REWIND_MS = 10_000;
const LONG_FORWARD_MS = 30_000;
/** Quiet time after the last skip before the batched seek is sent. */
const SEEK_COMMIT_DELAY_MS = 450;
const HOME_RECENT_SHELVES = ["recent"] as const;
const SIDEBAR_EXTRAS_DELAY_MS = 1_500;
const NAVIGATION_RETRY_DELAYS_MS = [1_000, 4_000];
const PLAYBACK_RATE_OPTIONS = [0.5, 0.75, 1, 1.25, 1.5, 2];
/** Autoplay stops to check after this many episodes without a key, tap or click. */
const EPISODES_BEFORE_ASKING = 4;
/** Buttons over the picture that a remote can press while the controls are hidden. */
const TV_OVERLAYS = ".watch-skip-segment, .watch-next-up-overlay, .playback-problem";

function generateWatchLaunchToken(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function readConsumedWatchLaunchToken(): string | null {
  if (typeof window === "undefined") {
    return null;
  }
  try {
    return window.sessionStorage.getItem(CONSUMED_WATCH_LAUNCH_TOKEN_KEY);
  } catch {
    return null;
  }
}

function writeConsumedWatchLaunchToken(token: string): void {
  if (typeof window === "undefined") {
    return;
  }
  try {
    window.sessionStorage.setItem(CONSUMED_WATCH_LAUNCH_TOKEN_KEY, token);
  } catch {
    // Ignore storage failures; launch intents still fall back to route-state guards.
  }
}

function readWatchStopCooldownUntilMs(): number {
  if (typeof window === "undefined") {
    return 0;
  }
  try {
    const value = window.sessionStorage.getItem(WATCH_STOP_COOLDOWN_UNTIL_MS_KEY);
    const parsed = value ? Number.parseInt(value, 10) : 0;
    return Number.isFinite(parsed) ? parsed : 0;
  } catch {
    return 0;
  }
}

function writeWatchStopCooldownUntilMs(value: number): void {
  if (typeof window === "undefined") {
    return;
  }
  try {
    window.sessionStorage.setItem(WATCH_STOP_COOLDOWN_UNTIL_MS_KEY, String(value));
  } catch {
    // Ignore storage failures; the in-memory stop guards still apply.
  }
}

function watchLaunchBlocked(): boolean {
  return readWatchStopCooldownUntilMs() > Date.now();
}

// A transparent 1×1 GIF: Android WebView otherwise paints its white play-button poster.
const TRANSPARENT_POSTER = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

function resolvePlaybackAssetUrl(url: string): string {
  if (typeof window === "undefined") {
    return url;
  }
  try {
    return new URL(url, window.location.href).href;
  } catch {
    return url;
  }
}

export function App({
  runtimeFactory = createVoltRuntime,
}: {
  runtimeFactory?: RuntimeFactory;
}) {
  useLanguage();
  const endpoint = useMemo(() => resolveBrowserEndpoint(), []);
  const [state, setState] = useState<AppRuntimeState>({
    runtime: null,
    ready: false,
    auth: DEFAULT_AUTH,
    connection: DEFAULT_CONNECTION,
    playerShell: DEFAULT_PLAYER_SHELL,
  });

  useEffect(() => {
    let active = true;
    let runtime: VoltRuntimeLike | null = null;
    let listenerId: number | null = null;

    void (async () => {
      runtime = await runtimeFactory(endpoint);
      const resolvedRuntime = runtime;
      if (!active) {
        resolvedRuntime.dispose();
        return;
      }

      listenerId = resolvedRuntime.subscribe((event: RuntimeEvent) => {
        startTransition(() => {
          setState((current) => ({
            ...current,
            auth: normalizeAuthSnapshot(event?.authSnapshot),
            connection: normalizeConnectionSnapshot(event?.connectionSnapshot),
            playerShell: normalizePlayerShellSnapshot(event?.playerShellSnapshot),
          }));
        });
      });

      const syncState = (ready: boolean) =>
        startTransition(() => {
          setState({
            runtime: resolvedRuntime,
            ready,
            auth: normalizeAuthSnapshot(resolvedRuntime.authSnapshot()),
            connection: normalizeConnectionSnapshot(resolvedRuntime.connectionSnapshot()),
            playerShell: normalizePlayerShellSnapshot(resolvedRuntime.playerShellSnapshot()),
          });
        });

      syncState(false);
      try {
        if (shouldForceBrowserSessionRefresh()) {
          await resolvedRuntime.refreshBrowserSession(readActiveAccount()?.userId ?? null);
        } else {
          await resolvedRuntime.maybeRestoreBrowserSession();
        }
      } catch (error) {
        console.error("Failed to restore browser session", error);
      }
      syncState(true);
    })();

    return () => {
      active = false;
      if (runtime && listenerId !== null) {
        runtime.unsubscribe(listenerId);
        runtime.dispose();
      }
    };
  }, [endpoint, runtimeFactory]);

  return (
    <div className="volt-presentation" data-device={isTelevision(navigator.userAgent) ? "television" : "standard"}>
      <BrowserRouter>
        <BrowseNavigationSupport />
        <TelevisionAppSupport />
        <ArtworkAccessToken.Provider value={state.auth.access_token}>
          <AppRoutes state={state} />
        </ArtworkAccessToken.Provider>
      </BrowserRouter>
    </div>
  );
}

function shouldForceBrowserSessionRefresh(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  const pathname = window.location.pathname.replace(/\/+$/, "") || "/";
  return pathname !== PLAYER_SIGN_IN_ROUTE;
}

function AppRoutes({ state }: { state: AppRuntimeState }) {
  usePlayerPreferencesSync(state.runtime, state.auth.is_authenticated ? state.auth.access_token : null);
  const viewer = state.auth.is_authenticated ? state.auth.viewer?.profile : null;
  useSavedLanguage(viewer?.id, state.auth.access_token);
  useDownloadsSync(state.runtime, viewer ? { id: viewer.id, name: viewer.display_name } : null,
    state.ready && !state.auth.is_authenticated && state.connection.state === "signed_out", state.auth.access_token);
  if (!state.ready || !state.runtime) {
    return <BrowseSkeleton label={t("Loading VOLT")} hero />;
  }

  const effectiveAuth = state.auth;

  return (
    <BrowseHistory key={effectiveAuth.is_authenticated ? effectiveAuth.viewer?.profile.id : "signed-out"}>
      {effectiveAuth.viewer && <GuideReminderAlerts key={effectiveAuth.viewer.profile.id} profile={effectiveAuth.viewer.profile.id} />}
      <SyncPlayNavigator accessToken={effectiveAuth.is_authenticated ? effectiveAuth.access_token : null} />
      <RemoteReceiver signedIn={effectiveAuth.is_authenticated} />
      <Routes>
      <Route
        path={PLAYER_SIGN_IN_ROUTE}
        element={<AuthFlow runtime={state.runtime} auth={effectiveAuth} />}
      />
      <Route
        path={ACCOUNT_LINK_ROUTE}
        element={<AccountLinkPage runtime={state.runtime} auth={effectiveAuth} />}
      />
      <Route
        path={SINGLE_SIGN_ON_ROUTE}
        element={<SingleSignOnPage runtime={state.runtime} auth={effectiveAuth} />}
      />
      <Route
        path={`${PLAYER_WATCH_ROUTE}/:playableRef`}
        element={
          <ProtectedWatchPage
            runtime={state.runtime}
            auth={effectiveAuth}
            connection={state.connection}
          />
        }
      />
      <Route
        path="/*"
        element={
          <ProtectedBrowseShell
            runtime={state.runtime}
            auth={effectiveAuth}
            connection={state.connection}
            playerShell={state.playerShell}
          />
        }
      />
    </Routes>
      <BrowseContentFocus />
    </BrowseHistory>
  );
}

/** Pages with a fixed name. Libraries, titles and seasons name themselves once they load. */
function sectionTitle(pathname: string, search: string): string | null {
  const path = pathname.replace(/\/+$/, "");
  const params = new URLSearchParams(search);
  if (path === "/player/discover") return params.get("channel") ?? (params.get("view") === "libraries" ? t("Library") : t("Search"));
  const names: Record<string, string> = {
    [PLAYER_HOME_ROUTE.replace(/\/+$/, "")]: t("Home"), "/player/browse/movies": t("Movies"), "/player/browse/shows": t("Shows"),
    "/player/browse/anime": t("Anime"), "/player/collections": t("Collections"), "/player/my-list": t("My List"), "/player/music": t("Music"), "/player/books": t("Books"),
    "/player/live-tv": t("Live TV"), "/player/settings": t("Settings"), [NOTIFICATIONS_ROUTE]: t("Notifications"),
  };
  return names[path] ?? null;
}

function ProtectedBrowseShell({
  runtime,
  auth,
  connection,
  playerShell,
}: {
  runtime: VoltRuntimeLike;
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
  playerShell: PlayerShellSnapshot;
}) {
  const location = useLocation();
  const catalogueRevision = useCatalogueRevision(runtime);
  const liveTvEnabled = useLiveTvEnabled(runtime);
  const musicAudio = useRef<HTMLAudioElement>(null);
  const homeRoute = location.pathname.replace(/\/$/, "") === PLAYER_ROOT_ROUTE;
  const scrolled = useScrolled();
  usePageTitle(sectionTitle(location.pathname, location.search));

  if (!auth.is_authenticated) {
    return (
      <Navigate
        to={PLAYER_SIGN_IN_ROUTE}
        replace
        state={{ from: `${location.pathname}${location.search}` }}
      />
    );
  }

  return (
    <InboxProvider key={auth.viewer?.profile.id} runtime={runtime}>
    <AudiobookProvider accessToken={auth.access_token} onPlaying={() => musicAudio.current?.pause()}>
    <div className={`app-shell browse-shell${homeRoute ? " is-home" : ""}${/^\/player\/[^/]+\/[^/]+(\/season\/[^/]+)?\/?$/.test(location.pathname) && !/^\/player\/(browse|collections|books|plugins)\//.test(location.pathname) ? " is-title" : ""}${/^\/player\/[^/]+\/[^/]+\/season\//.test(location.pathname) ? " is-season" : ""}${scrolled ? " is-scrolled" : ""}`}>
      <a className="browse-skip-link" href="#browse-content">{t("Skip to content")}</a>
      <Sidebar auth={auth} connection={connection} runtime={runtime} liveTvEnabled={liveTvEnabled} />
      <nav className="browse-side-rail" aria-label={t("Browse shortcuts")}>
        <Link to={PLAYER_HOME_ROUTE} aria-current={location.pathname.replace(/\/+$/, "") === PLAYER_HOME_ROUTE ? "page" : undefined} aria-label={t("Home dashboard")} title={t("Home")}><BrowseIcon name="home" /><small>{t("Home")}</small></Link>
        <Link to="/player/discover?view=libraries" aria-current={location.pathname === "/player/discover" && location.search.includes("view=libraries") ? "page" : undefined} aria-label={t("Browse libraries")} title={t("Library")}><BrowseIcon name="library" /><small>{t("Library")}</small></Link>
        {liveTvEnabled || location.pathname === "/player/live-tv" ? <Link to="/player/live-tv" aria-current={location.pathname === "/player/live-tv" ? "page" : undefined} title={t("Live TV")}><BrowseIcon name="live" /><small>{t("Live TV")}</small></Link> : null}
        <Link to="/player/discover" aria-current={location.pathname === "/player/discover" && (!location.search || location.search.startsWith("?q=")) ? "page" : undefined} aria-label={t("Search titles")} title={t("Search")}><BrowseIcon name="search" /><small>{t("Search")}</small></Link>
        <Link to="/player/my-list" aria-current={location.pathname === "/player/my-list" ? "page" : undefined} aria-label={t("Saved titles")} title={t("My List")}><BrowseIcon name="heart" /><small>{t("My List")}</small></Link>
        {downloadsBridge() ? <a href="#downloads" role="button" title={t("Downloads")} onClick={event => { event.preventDefault(); downloadsBridge()?.open(); }}><BrowseIcon name="download" /><small>{t("Downloads")}</small></a> : null}
      </nav>
      <main className="main-column" id="browse-content" tabIndex={-1}>
        <Header auth={auth} connection={connection} />
        <div className="page-wrap">
          <Routes>
            <Route path="/" element={<Navigate to={PLAYER_HOME_ROUTE} replace />} />
            <Route path={PLAYER_ROOT_ROUTE} element={<PlayerHomePage runtime={runtime} auth={auth} />} />
            <Route path="/player/discover" element={<PlayerDiscoverPage runtime={runtime} />} />
            <Route path="/player/browse/:mediaKind" element={<DiscoveryTypePage runtime={runtime} revision={catalogueRevision} />} />
            <Route path={COLLECTIONS_ROUTE} element={<CollectionsPage runtime={runtime} revision={catalogueRevision} />} />
            <Route path={COLLECTION_ROUTE} element={<SavedListPage runtime={runtime} kind="collection" revision={catalogueRevision} />} />
            <Route path={PLAYLIST_ROUTE} element={<SavedListPage runtime={runtime} kind="playlist" revision={catalogueRevision} />} />
            <Route path="/player/my-list" element={<PlayerDiscoverPage runtime={runtime} favoritesOnly />} />
            <Route path="/player/music" element={<></>} />
            <Route path="/player/books" element={<BooksPage accessToken={auth.access_token} revision={catalogueRevision} canManage={auth.viewer?.profile.role === "admin"} />} />
            <Route path="/player/books/:bookId" element={<BookPage accessToken={auth.access_token} />} />
            <Route path="/player/books/:bookId/read" element={<BookReader accessToken={auth.access_token} />} />
            <Route path={PERSON_ROUTE} element={<PersonPage runtime={runtime} revision={catalogueRevision} />} />
            <Route path="/player/live-tv" element={<LiveTvRoute runtime={runtime} onPlaying={() => musicAudio.current?.pause()} />} />
            <Route path={ADDONS_ROUTE} element={<AddonRoute runtime={runtime} onPlaying={() => musicAudio.current?.pause()} />} />
            <Route path="/player/settings" element={<SettingsPage runtime={runtime} auth={auth} />} />
            <Route path={NOTIFICATIONS_ROUTE} element={<NotificationsPage />} />
            <Route path={PLUGIN_PAGE_ROUTE} element={<PlayerPluginPage runtime={runtime} />} />
            <Route path={OPEN_ROUTE} element={<OpenTitlePage runtime={runtime} />} />
            <Route path={REMOTE_ROUTE} element={<RemotePage />} />
            <Route path={QUICK_CONNECT_ROUTE} element={<LinkDevicePage accessToken={auth.access_token} />} />
            <Route
              path={`${PLAYER_ROOT_ROUTE}/:librarySlug/:titleSlug/season/:seasonSlug`}
              element={<PlayerSeasonPage runtime={runtime} />}
            />
            <Route
              path={`${PLAYER_ROOT_ROUTE}/:librarySlug/:titleSlug`}
              element={<PlayerTitlePage runtime={runtime} />}
            />
            <Route
              path={`${PLAYER_ROOT_ROUTE}/:librarySlug`}
              element={<PlayerLibraryPageView runtime={runtime} />}
            />
            <Route
              path="*"
              element={<PageNotFound />}
            />
          </Routes>
          <MusicPage auth={auth} audioRef={musicAudio} visible={location.pathname.replace(/\/$/, "") === "/player/music"} />
          <AudiobookBar hidden={/^\/player\/books\/[^/]+/.test(location.pathname)} />
        </div>
      </main>
      {!isTelevision(navigator.userAgent) && <RemoteBar />}
      {homeRoute && isTelevision(navigator.userAgent) && <TelevisionHomeHints />}
    </div>
    </AudiobookProvider>
    </InboxProvider>
  );
}

function ProtectedWatchPage({
  runtime,
  auth,
  connection,
}: {
  runtime: VoltRuntimeLike;
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
}) {
  const location = useLocation();
  const { playableRef = "" } = useParams();
  if (!auth.is_authenticated) {
    return (
      <Navigate
        to={PLAYER_SIGN_IN_ROUTE}
        replace
        state={{ from: `${location.pathname}${location.search}` }}
      />
    );
  }
  return <RemoteGate playableRef={playableRef}><ModernWatchPage runtime={runtime} connection={connection} /></RemoteGate>;
}

function Sidebar({
  auth,
  connection,
  runtime,
  liveTvEnabled,
}: {
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
  runtime: VoltRuntimeLike;
  liveTvEnabled: boolean;
}) {
  const navigate = useNavigate();
  const location = useLocation();
  const [signOutError, setSignOutError] = useState<string | null>(null);
  const [types, setTypes] = useState<{movies:number;shows:number;anime:number}>({movies:0,shows:0,anime:0});
  const catalogueRevision = useCatalogueRevision(runtime);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const profileRef = useRef<HTMLDetailsElement>(null);
  const pendingMenuDestination = useRef<string | null>(null);
  const currentDestination = location.pathname + location.search;
  useLayoutEffect(() => {
    if (pendingMenuDestination.current === currentDestination) {
      pendingMenuDestination.current = null;
      focusBrowseContent();
    }
  }, [currentDestination, location.key]);
  const phone = usePhoneLayout();
  const unread = useInbox()?.unread ?? 0;
  const television = isTelevision(navigator.userAgent);
  useEffect(() => {
    if (profileRef.current) profileRef.current.open = false;
  }, [location.pathname]);
  useEffect(() => {
    const close = (event: PointerEvent) => {
      if (event.target instanceof Node && !profileRef.current?.contains(event.target) && profileRef.current) profileRef.current.open = false;
    };
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, []);

  useEffect(() => {
    let active = true;
    let timer: number | undefined;
    const load = async (retryDelays: number[]) => {
      try {
        const data = await runtime.loadDiscoveryNavigation() as { discoveryNavigation: {movies:number;shows:number;anime:number} };
        if (active) { setTypes(data.discoveryNavigation); setError(null); }
      } catch {
        if (!active) return;
        // A brief hiccup, such as a server that is still starting, mends itself.
        const [delay, ...rest] = retryDelays;
        if (delay === undefined) setError(t("Browse categories couldn’t load."));
        else timer = window.setTimeout(() => void load(rest), delay);
      }
    };
    void load(NAVIGATION_RETRY_DELAYS_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [catalogueRevision, runtime, retry]);

  // Links to pages that would only repeat another link (Library when Movies,
  // Shows and Music already reach every library) or show an empty page
  // (Collections before any exist) stay out of the menu. Checked after the
  // page's own content has loaded, since runtime calls run one at a time.
  const [extras, setExtras] = useState({ otherLibraries: false, collections: false, music: false, books: false, youtube: null as string | null, kinds: {} as Record<string, string> });
  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(() => {
      void runtime.loadPlayerLibraries().then(data => {
        const libraries = (data as { playerLibraries?: { slug?: string; kind?: string; isMusic?: boolean; collectionType?: string | null }[] }).playerLibraries ?? [];
        const other = libraries.some(library => !isMusicLibrary(library) && !isBooksLibrary(library) && !["MOVIES", "SERIES"].includes(library.kind?.toUpperCase() ?? ""));
        if (active) setExtras(current => ({ ...current, otherLibraries: other, music: libraries.some(isMusicLibrary), books: libraries.some(isBooksLibrary),
          youtube: libraries.find(library => library.collectionType?.toLowerCase() === "youtube")?.slug ?? null,
          kinds: Object.fromEntries(libraries.map(library => [library.slug ?? "", library.kind?.toUpperCase() ?? ""])) }));
      }).catch(() => { if (active) setExtras(current => ({ ...current, otherLibraries: true, music: true })); });
      void (runtime.loadSavedLists?.() ?? Promise.resolve(null)).then(lists => {
        if (active) setExtras(current => ({ ...current, collections: !!lists && lists.collections.length + lists.playlists.length > 0 }));
      }).catch(() => { if (active) setExtras(current => ({ ...current, collections: true })); });
    }, SIDEBAR_EXTRAS_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [catalogueRevision, runtime]);
  // A new library's titles are counted by a job that runs every 15 seconds, so
  // the first count can be zero. Ask again for a while instead of leaving
  // Movies and Shows out of the menu until the next visit.
  const uncounted = types.movies + types.shows + types.anime === 0
    && Object.values(extras.kinds).some(kind => kind === "MOVIES" || kind === "SERIES");
  useEffect(() => {
    if (!uncounted) return;
    let left = 8;
    const timer = window.setInterval(() => {
      setRetry(value => value + 1);
      left -= 1;
      if (left === 0) window.clearInterval(timer);
    }, 3000);
    return () => window.clearInterval(timer);
  }, [uncounted]);
  const onLibraries = location.pathname === "/player/discover" && location.search.includes("view=libraries");
  const showLibraryLink = extras.otherLibraries || onLibraries || types.movies + types.shows + types.anime === 0;
  const showCollectionsLink = extras.collections || location.pathname.startsWith(COLLECTIONS_ROUTE);
  // Music appears once a library of that type exists (or while you're on the page).
  const showMusicLink = extras.music || location.pathname.startsWith("/player/music");

  const pluginPages = usePlayerPluginPages(runtime);
  const adminRoute = isTelevision(navigator.userAgent) ? null : firstAllowedAdminRoute(auth);
  const path = location.pathname.replace(/\/+$/, "");
  const onDiscover = location.pathname === "/player/discover";
  const section = (to: string) => path === to || path.startsWith(`${to}/`);
  // A library, or a title inside one, belongs to the menu entry that leads to it.
  const librarySlug = path.split("/")[2] ?? "";
  const libraryKind = librarySlug !== extras.youtube && !section("/player/music") && !section("/player/books") ? extras.kinds[librarySlug] : undefined;
  const inMovies = libraryKind === "MOVIES" && types.movies > 0, inShows = libraryKind === "SERIES" && types.shows > 0;
  const navItems: MainNavItem[] = [
    { key: "search", to: "/player/discover", label: t("Search"), icon: "search", extra: true, current: onDiscover && !onLibraries },
    { key: "home", to: PLAYER_HOME_ROUTE, label: t("Home"), icon: "home", current: path === PLAYER_HOME_ROUTE },
    ...(types.movies > 0 ? [{ key: "movies", to: "/player/browse/movies", label: t("Movies"), icon: "movies", current: section("/player/browse/movies") || inMovies } as const] : []),
    ...(types.shows > 0 ? [{ key: "shows", to: "/player/browse/shows", label: t("Shows"), icon: "shows", current: section("/player/browse/shows") || inShows } as const] : []),
    ...(types.anime > 0 ? [{ key: "anime", to: "/player/browse/anime", label: t("Anime"), icon: "anime", current: section("/player/browse/anime") } as const] : []),
    ...(showMusicLink ? [{ key: "music", to: "/player/music", label: t("Music"), icon: "music", current: section("/player/music") } as const] : []),
    ...(extras.books || section("/player/books") ? [{ key: "books", to: "/player/books", label: t("Books"), icon: "books", current: section("/player/books") } as const] : []),
    // The first YouTube library gets its own link.
    ...(extras.youtube ? [{ key: "youtube", to: playerLibraryRoute(extras.youtube), label: "YouTube", icon: "youtube", current: section(playerLibraryRoute(extras.youtube)) } as const] : []),
    ...(showLibraryLink ? [{ key: "library", to: "/player/discover?view=libraries", label: t("Library"), icon: "library", extra: true, current: onLibraries || (!!libraryKind && !inMovies && !inShows) } as const] : []),
    ...(showCollectionsLink ? [{ key: "collections", to: "/player/collections", label: t("Collections"), icon: "collections", current: section("/player/collections") } as const] : []),
    { key: "my-list", to: "/player/my-list", label: t("My List"), icon: "heart", current: section("/player/my-list") },
    // Other layouts have a bell in the bar.
    ...(television ? [{ key: "notifications", to: NOTIFICATIONS_ROUTE, label: unread ? t("Notifications ({count})", { count: unread }) : t("Notifications"), icon: "bell", extra: true, current: path === NOTIFICATIONS_ROUTE } as const] : []),
    { key: "settings", to: "/player/settings", label: t("Settings"), icon: "settings", extra: true, current: path === "/player/settings" },
    ...(liveTvEnabled ? [{ key: "live-tv", to: "/player/live-tv", label: t("Live TV"), icon: "live", current: section("/player/live-tv") } as const] : []),
    // The desktop bar shows Server as an icon beside search instead; the TV menu and tablet rail keep it.
    ...(adminRoute ? [{ key: "server", to: adminRoute, label: t("Server"), icon: "server", external: true, extra: true, current: false } as const] : []),
  ];

  return (
    <aside className="sidebar" onClickCapture={event => {
      const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>("a[href]") : null;
      if (television && link) {
        if (profileRef.current) profileRef.current.open = false;
        const destination = link.pathname + link.search;
        if (destination === currentDestination) focusBrowseContent();
        else pendingMenuDestination.current = destination;
      }
    }}>
      <Link to={PLAYER_HOME_ROUTE} className="browse-brand" aria-label={t("VOLT home")}>
        <img className="charged-play" src={chargedPlay} alt="" /><span>VOLT</span>
      </Link>
      <HistoryButtons />
      <MainNavigation items={navItems} />
      {error ? <div className="browse-navigation-error" role="status">{error} <button className="text-button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></div> : null}
      <QuickSearch runtime={runtime} />
      <Link className="browse-search-link" to="/player/discover" aria-label={t("Search library")}><BrowseIcon name="search" /></Link>
      {adminRoute ? <a className="browse-server-link" href={adminRoute} aria-label={t("Server settings")} title={t("Server settings")}><BrowseIcon name="server" /></a> : null}
      {!television && <CastButton className="browse-cast-button" />}
      {!television && <NotificationsBell />}
      <details ref={profileRef} className="browse-profile" onKeyDown={event => {
        if ((event.key === "Escape" || television && isTelevisionBackKey(event)) && event.currentTarget.open) { event.preventDefault(); event.stopPropagation(); event.currentTarget.open = false; event.currentTarget.querySelector("summary")?.focus(); }
      }}><summary aria-label={t("Account menu")}><span className="browse-profile-avatar">{(auth.viewer?.profile.display_name ?? "V").slice(0, 1)}</span><span className="sidebar-profile-name">{auth.viewer?.profile.display_name ?? t("Account")}</span></summary>
        <div><strong>{auth.viewer?.profile.display_name}</strong>
        {auth.viewer ? <small className="browse-profile-username">@{auth.viewer.profile.username}</small> : null}
        {phone && !television && <div className="compact-browse-links" aria-label={t("Browse")}>
          {types.movies > 0 && <Link to="/player/browse/movies">{t("Movies")}</Link>}
          {types.shows > 0 && <Link to="/player/browse/shows">{t("Shows")}</Link>}
          {types.anime > 0 && <Link to="/player/browse/anime">{t("Anime")}</Link>}
          <Link to="/player/music">{t("Music")}</Link>
          {extras.books && <Link to="/player/books">{t("Books")}</Link>}
          {showCollectionsLink && <Link to="/player/collections">{t("Collections")}</Link>}
          {adminRoute && <a href={adminRoute}>{t("Server")}</a>}
        </div>}
        {downloadsBridge() && !television ? <button type="button" className="secondary-button" onClick={() => downloadsBridge()?.open()}>{t("Downloads")}</button> : null}
        {pluginPages.map(page => <Link key={`${page.plugin}/${page.page}`} to={pluginPageRoute("player", page.plugin, page.page)}>{page.title}</Link>)}
        <Link to="/player/settings">{t("Account & playback settings")}</Link>
        <button
          className="secondary-button"
          onClick={() => {
            // Keep this account signed in; the selector can come straight back.
            navigate(PLAYER_SIGN_IN_ROUTE, {
              state: { switchAccount: true, from: `${location.pathname}${location.search}` },
            });
          }}
        >
          {t("Switch account")}
        </button>
        <button
        className="secondary-button"
        onClick={async () => {
          const active = readActiveAccount();
          setSignOutError(null);
          try {
            await runtime.signOutBrowser(auth.session?.id ?? null);
          } catch {
            // The server still holds this session, so stay signed in and say so.
            setSignOutError(t("Couldn't reach the server to sign out. Check the connection and try again."));
            return;
          }
          if (active && active.userId === auth.viewer?.profile.id) {
            await runtime.signOutSavedAccount?.(active.serverId, active.userId).catch(() => false);
            writeActiveAccount(null);
          }
          navigate(PLAYER_SIGN_IN_ROUTE, { replace: true });
        }}
      >
        {t("Sign out")}
      </button>
      {signOutError ? <p className="browse-profile-error" role="alert">{signOutError}</p> : null}</div></details>
    </aside>
  );
}

function Header({
  auth,
  connection,
}: {
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
}) {
  return connection.last_error ? <div className="connection-banner" role="status">{connection.last_error}</div> : null;
}

function useCatalogueRevision(runtime: VoltRuntimeLike) {
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      clearTimeout(timer);
      timer = setTimeout(() => setRevision((value) => value + 1), 200);
    };
    const listener = runtime.subscribe((event) => {
      if (invalidatesBrowse(event)) refresh();
    });
    window.addEventListener("focus", refresh);
    return () => {
      clearTimeout(timer);
      runtime.unsubscribe(listener);
      window.removeEventListener("focus", refresh);
    };
  }, [runtime]);
  return revision;
}

function usePhoneLayout() {
  const [phone, setPhone] = useState(() => window.matchMedia?.("(max-width: 700px)")?.matches ?? false);
  useEffect(() => {
    const query = window.matchMedia?.("(max-width: 700px)");
    const resize = () => setPhone(query?.matches ?? false);
    query?.addEventListener("change", resize);
    return () => query?.removeEventListener("change", resize);
  }, []);
  return phone;
}

function PlayerHomePage({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const navigate = useNavigate();
  const play = (ref: string, resume: boolean) => navigate(playerWatchRoute(ref), { state: watchLaunchState(resume ? "resume" : "beginning") });
  const catalogueRevision = useCatalogueRevision(runtime);
  const [home, setHome] = useState<PlayerHome | null>(null);
  const television = isTelevision(navigator.userAgent);
  const [showAllWatching, setShowAllWatching] = useState(false);
  const phone = usePhoneLayout();
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    runtime.setPlayerShellIdle();
    void runtime.loadPlayerHome().then(data => {
      if (!active) return;
      setHome((data as { playerHome?: PlayerHome | null }).playerHome ?? null);
      setError(null);
    }).catch(caught => { if (active) setError(String(caught)); });
    return () => { active = false; };
  }, [runtime, catalogueRevision]);

  return (
    <PageSection
      title={t("Home")}
      description={t("Your next great watch starts here.")}
    >
      {error ? <div className="error-card">{error}</div> : null}
      {!home ? (
        !error ? <BrowseSkeleton label={t("Loading your library")} hero /> : null
      ) : (
        <div className="detail-stack home-layout">
          {television && <TelevisionHomeClock />}
          <div className="tablet-home-heading"><h2>{homeGreeting(auth.viewer?.profile.display_name)}</h2></div>
          <HomeFirstView television={television}>
            <HomeFeature home={home} runtime={runtime} onPlay={play}
              canManageLibrary={!isTelevision(navigator.userAgent) && (auth.viewer?.profile.role === "admin" || auth.access.global.includes("library_admin"))} />
            {(home.continueWatching.length > 0 || television && home.nextUp.length > 0) &&
              <div className="home-continue"><BrowseShelf title={television ? t("Up next for you") : t("Continue Watching")}
                expanded={showAllWatching && !television}
                action={!television && home.continueWatching.length > 4 &&
                  <button className="home-shelf-toggle" aria-expanded={showAllWatching}
                    onClick={() => setShowAllWatching(value => !value)}>{showAllWatching ? t("Show less") : t("View all")}</button>}>
                {home.continueWatching.map(entry => <ContinueWatchingCard key={entry.playableRef} entry={entry} />)}
                {television && home.nextUp.filter(next => !home.continueWatching.some(entry => entry.librarySlug === next.librarySlug && entry.titleSlug === next.titleSlug))
                  .map(entry => <ContinueWatchingCard key={entry.playableRef} entry={entry} />)}
              </BrowseShelf></div>}
          </HomeFirstView>
          <StartedBooks accessToken={auth.access_token} revision={catalogueRevision} />
          <AddonHomeShelves runtime={runtime} />

          {home.recentRails.filter(rail => rail.items.length > 0).map(({ library, items }) =>
            <section className="browse-shelf recent-grid" key={library.id} aria-label={t("Recently added to {name}", { name: library.name })}>
              <div className="shelf-heading"><h3>{t("Recently added · {name}", { name: library.name })}</h3><Link to={playerLibraryRoute(library.slug)}>{t("View library")}</Link></div>
              <ExpandableTitles title={library.name} items={items} librarySlug={library.slug} runtime={runtime} onPlay={play} grid={!phone} externalHeading />
            </section>)}
          <div id="home-music-slot" />
          {/* Each library already has its own "Recently added" row above. */}
          <DiscoveryShelves runtime={runtime} revision={catalogueRevision}
            omitShelves={home.recentRails.some(rail => rail.items.length > 0) ? HOME_RECENT_SHELVES : undefined} />
        </div>
      )}
    </PageSection>
  );
}

function HomeFirstView({ television, children }: { television: boolean; children: ReactNode }) {
  if (!television) return <>{children}</>;
  return <div className="home-first-view">{children}</div>;
}

function TelevisionHomeHints() {
  const nativeOptions = / Android TV$/.test(navigator.userAgent) && /; wv\)/.test(navigator.userAgent);
  return <footer className="tv-home-hints">
    <span><kbd>OK</kbd> <span className="hint-select">{t("Select")}</span><span className="hint-play">{t("Play")}</span></span>
    <span>{rich("{key} Browse", { key: <kbd>&#9664; &#9654;</kbd> })}</span>
    {nativeOptions && <span>{rich("<kbd>Menu</kbd> Options", { kbd: text => <kbd>{text}</kbd> })}</span>}
  </footer>;
}

function TelevisionHomeClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 30000);
    return () => window.clearInterval(timer);
  }, []);
  return <time className="tv-home-clock" dateTime={now.toISOString()}>{now.toLocaleTimeString(locale(), {hour: "2-digit", minute: "2-digit"})}</time>;
}

function homeGreeting(name?: string | null) {
  const hour = new Date().getHours();
  const greeting = hour < 12 ? t("Good morning") : hour < 18 ? t("Good afternoon") : t("Good evening");
  return name ? `${greeting}, ${name}` : greeting;
}

function ContinueWatchingCard({ entry }: { entry: PlayerHome["continueWatching"][number] | PlayerNextUpEntry }) {
  const television = isTelevision(navigator.userAgent);
  const resumable = "resumable" in entry && entry.resumable;
  const position = "positionMs" in entry ? entry.positionMs : 0;
  const remaining = resumable && entry.runtimeMs && entry.runtimeMs > position
    ? t("{time} left", { time: formatRuntime(entry.runtimeMs - position) }) : undefined;
  const episode = entry.playableTitle !== entry.title ? entry.playableTitle : undefined;
  const name = `${entry.title}${episode ? ` — ${episode}` : ""}`;
  return <article className="continue-card" data-browse-card={television || undefined}>
    <WatchLaunchLink className="continue-play" playableRef={entry.playableRef}
      browseIdentity={entry.playableRef} browsePrimary={television}
      startMode={resumable ? "resume" : "beginning"} ariaDescription={television ? [remaining, CARD_DETAILS_HINT].filter(Boolean).join(". ") : remaining}
      ariaLabel={resumable ? t("Resume {title}", { title: name }) : entry.playableRef.startsWith("episode:")
        ? `${episodePlayLabel(entry.playableRef, {entry, fallback: t("Play next episode:")})} ${name}` : t("Play {title}", { title: name })}>
      <div className="continue-artwork">
        <BrowseArtwork url={entry.backdropUrl ?? entry.posterUrl} title={entry.title} />
        <span className="continue-play-icon" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M9 5v14l11-7Z" /></svg></span>
        <PlaybackProgressMeter positionMs={position} runtimeMs={entry.runtimeMs} />
      </div>
      <div className="browse-caption">
        <strong>{entry.title}</strong>
        {(episode || remaining) && <span>
          {episode && <span>{episode}</span>}
          {episode && remaining && " · "}
          {remaining && <span className="tech-value">{remaining}</span>}
        </span>}
      </div>
    </WatchLaunchLink>
    {television && <Link className="tv-card-details" data-browse-details data-browse-item={`${entry.playableRef}:details`}
      to={playerTitleRoute(entry.librarySlug, entry.titleSlug)} aria-label={t("Details for {title}", { title: entry.title })}>{t(CARD_DETAILS_HINT)}</Link>}
  </article>;
}

/** Home with nothing to watch. A server may still hold music or books. */
function EmptyHome({ runtime, canManageLibrary }: { runtime: VoltRuntimeLike; canManageLibrary: boolean }) {
  const [listen, setListen] = useState({ music: false, books: false });
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerLibraries?.().then(data => {
      const libraries = (data as { playerLibraries?: { kind?: string; isMusic?: boolean; collectionType?: string | null }[] }).playerLibraries ?? [];
      if (active) setListen({ music: libraries.some(isMusicLibrary), books: libraries.some(isBooksLibrary) });
    }).catch(() => { /* The general message still applies. */ });
    return () => { active = false; };
  }, [runtime]);
  if (listen.music || listen.books) return (
    <section className="home-feature home-empty">
      <div className="home-feature-copy">
        <h2>{t("No films or shows yet")}</h2>
        <div className="preview-actions">
          {listen.books && <Link className="primary-button" to="/player/books">{t("Open books")}</Link>}
          {listen.music && <Link className={listen.books ? "secondary-button" : "primary-button"} to="/player/music">{t("Open music")}</Link>}
        </div>
      </div>
    </section>
  );
  return (
    <section className="home-feature home-empty">
      <div className="home-feature-copy">
        <h2>{t("Your library is empty")}</h2>
        {canManageLibrary
          ? <a className="primary-button" href="/admin/library">{t("Set up your library")}</a>
          : <div className="home-empty-note">{t("You’re signed in, but there’s nothing for you to watch yet. If you expected something here, ask the person who runs this server which libraries they’ve shared with you.")}</div>}
      </div>
    </section>
  );
}

function HomeFeature({ home, runtime, onPlay, canManageLibrary }: { home: PlayerHome; runtime: VoltRuntimeLike; onPlay: (ref: string, resume: boolean) => void; canManageLibrary: boolean }) {
  const television = isTelevision(navigator.userAgent);
  const [preview, setPreview] = useState<BrowseSelection | null>(null);
  const [detail, setDetail] = useState<RichTitle | null>(null);
  const [favorite, setFavorite] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const resume = home.continueWatching[0];
  const rail = home.recentRails.find((candidate) => candidate.items.some((item) => item.backdropUrl || item.posterUrl))
    ?? home.recentRails.find((candidate) => candidate.items.length > 0);
  const recent = rail?.items.find((item) => item.backdropUrl || item.posterUrl) ?? rail?.items[0];
  const feature = resume ?? recent;
  const librarySlug = resume?.librarySlug ?? rail?.library.slug ?? "";
  const trigger = useRef<HTMLButtonElement>(null);
  const playButton = useRef<HTMLButtonElement>(null);
  const pending = useRef(false);
  useEffect(() => () => { pending.current = false; }, []);
  const heroPlayback = resume ? { ref: resume.playableRef, resume: !!resume.resumable } : titlePlayback(detail) ?? titlePlayback(recent);
  const canPlay = !!heroPlayback || !!(television && recent?.kind === "SERIES");
  useEffect(() => {
    if (isTelevision(navigator.userAgent) && document.activeElement === document.body && !document.querySelector("[data-restoring-focus]")) {
      playButton.current?.focus({preventScroll: true});
    }
  }, [feature?.titleSlug, canPlay]);
  useEffect(() => {
    let active = true;
    setDetail(null); setError(null); setFavorite(false);
    if (feature) void runtime.loadPlayerTitle(librarySlug, feature.titleSlug).then((result) => {
      if (!active) return;
      const value = (result as { playerTitle?: RichTitle }).playerTitle ?? null;
      setDetail(value); setFavorite(value?.userData?.isFavorite ?? false);
    }).catch(() => { /* The catalogue hero remains available during a detail refresh. */ });
    return () => { active = false; };
  }, [runtime, librarySlug, feature?.titleSlug]);
  if (!feature) return <EmptyHome runtime={runtime} canManageLibrary={canManageLibrary} />;
  const matchingTitle = home.recentRails.filter((shelf) => shelf.library.slug === librarySlug).flatMap((shelf) => shelf.items)
    .find((title) => title.titleSlug === feature.titleSlug);
  const selection = matchingTitle ?? (detail ? { ...detail, runtimeMs: null } : null);
  const playable = heroPlayback?.ref;
  async function playFeature() {
    if (heroPlayback) { onPlay(heroPlayback.ref, heroPlayback.resume); return; }
    if (!feature || pending.current) return;
    pending.current = true;
    setError(null);
    try {
      const playback = await resolveTitlePlayback(runtime, librarySlug, feature.titleSlug, detail);
      if (!pending.current) return;
      if (playback) onPlay(playback.ref, playback.resume);
      else setError(t("No playable episodes are available."));
    } catch { if (pending.current) setError(t("Playback couldn’t start. Try again.")); }
    finally { pending.current = false; }
  }
  async function save() {
    if (!detail) return;
    setSaving(true); setError(null);
    try { const result = await runtime.setUserItemFavorite(detail.titleRef, !favorite); setFavorite(result.setUserItemFavorite.isFavorite); }
    catch (reason) { setError(String(reason)); }
    finally { setSaving(false); }
  }
  return <>
    <section className="home-feature" aria-label={t("Featured title")}>
    <BrowseArtwork url={detail?.backdropUrl ?? feature.backdropUrl ?? feature.posterUrl} title={feature.title} eager />
    <div className="home-feature-copy">
      <span className="eyebrow">{resume ? t("Pick up where you left off") : t("New to your library")}</span>
      <h2><TitleIdentity title={feature.title} logoUrl={detail?.metadata?.logoUrl} /></h2>
      <TitleFacts detail={detail} fallback={{ subtitle: feature.subtitle, runtimeMs: detail?.runtimeMs ?? null }} showFormats={!television} />
      <p>{detail?.summary ?? matchingTitle?.summary}</p>
      {resume?.resumable && !!resume.runtimeMs && <div className="hero-charge">
        <PlaybackProgressMeter positionMs={resume.positionMs} runtimeMs={resume.runtimeMs} />
        <span className="tech-value elapsed">{t("{time} of {total}", { time: formatRuntime(resume.positionMs), total: formatRuntime(resume.runtimeMs) })}</span>
        <span className="tech-value remaining">{t("{time} left", { time: formatRuntime(Math.max(0, resume.runtimeMs - resume.positionMs)) })}</span>
      </div>}
      <div className="preview-actions">
        {canPlay ? <button ref={playButton} className="primary-button" data-browse-item={`hero:${librarySlug}/${feature.titleSlug}`}
          onClick={() => void playFeature()}>▶ {heroPlayback?.resume ? t("Resume") : episodePlayLabel(playable, {entry: resume, title: detail ?? matchingTitle})}</button> : null}
        {!television && resume?.resumable && playable && <button className="secondary-button" onClick={() => onPlay(playable, false)}>{t("Start over")}</button>}
        {!television && detail && !resume?.resumable ? <TrailerButton runtime={runtime} titleRef={detail.titleRef} title={detail.title} hero /> : null}
        {!television && <button className="secondary-button" disabled={!detail || saving} aria-pressed={favorite} onClick={() => void save()}>{favorite ? "✓" : "+"} {t("My List")}</button>}
        {television ? <Link className="hero-info" to={playerTitleRoute(librarySlug, feature.titleSlug)}><span className="tv-info-label">{t("More info")}</span></Link>
          : selection ? <button ref={trigger} className="hero-info" title={t("More info")} aria-label={t("More info")} onClick={() => setPreview({ item: selection, librarySlug })}><span aria-hidden="true">i</span></button>
          : <Link className="secondary-button" to={playerTitleRoute(librarySlug, feature.titleSlug)}>{t("More info")}</Link>}
      </div>
      {error ? <p role="alert">{error}</p> : null}
    </div>
  </section>{preview ? <TitlePreview key={preview.item.titleRef} selected={preview} catalogue={home.recentRails.flatMap((row) => row.items.map((item) => ({ item, librarySlug: row.library.slug })))}
    runtime={runtime} onClose={() => { setPreview(null); trigger.current?.focus(); }} onSelect={setPreview} onPlay={onPlay} /> : null}</>;
}

const LIBRARY_BATCH = 60;

function PlayerLibraryPageView({ runtime }: { runtime: VoltRuntimeLike }) {
  const navigate = useNavigate();
  const catalogueRevision = useCatalogueRevision(runtime);
  const { librarySlug = "" } = useParams();
  const [page, setPage] = useState<PlayerLibraryPage | null>(null);
  const [filtering, setFiltering] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreFailed, setMoreFailed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const scope = useRef<HTMLElement>(null);
  const loaded = useRef(0);
  // Back needs every title that was scrolled into, or the old position no longer exists.
  const [restoreCount, setRestoreCount] = useBrowseState(`library:loaded:${librarySlug}`, 0);
  const generation = useRef(0);
  loaded.current = page?.library.slug === librarySlug ? page.items.length : 0;

  useEffect(() => {
    runtime.setPlayerShellIdle();
    if (!librarySlug) {
      setPage(null);
      return;
    }
    let active = true;
    const run = ++generation.current;
    setLoading(!page || page.library.slug !== librarySlug);
    setLoadingMore(false);
    setMoreFailed(false);
    // A catalogue refresh reloads everything already scrolled into, so the grid keeps its place.
    const limit = Math.max(LIBRARY_BATCH, loaded.current, restoreCount);
    void (async () => {
      try {
        const data = (await runtime.loadPlayerLibrary(librarySlug, {
          limit,
          offset: 0,
        })) as { playerLibrary?: PlayerLibraryPage | null };
        if (!active || run !== generation.current) return;
        setPage(data.playerLibrary ?? null);
        setError(null);
      } catch (caught) {
        if (active) setError(String(caught));
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => { active = false; };
  }, [librarySlug, runtime, catalogueRevision]);

  useEffect(() => {
    if (loaded.current > LIBRARY_BATCH) setRestoreCount(loaded.current);
  }, [page, librarySlug]);

  const hasMore = !!page && page.library.slug === librarySlug && page.items.length < page.totalCount;
  const loadMore = useCallback(() => {
    if (!page || loadingMore || page.items.length >= page.totalCount) return;
    const run = generation.current;
    const slug = page.library.slug;
    setLoadingMore(true);
    setMoreFailed(false);
    void (async () => {
      try {
        const data = (await runtime.loadPlayerLibrary(slug, {
          limit: LIBRARY_BATCH,
          offset: page.items.length,
        })) as { playerLibrary?: PlayerLibraryPage | null };
        if (run !== generation.current) return;
        const next = data.playerLibrary;
        setPage((current) => {
          if (!current || !next || current.library.slug !== slug) return current;
          const seen = new Set(current.items.map((item) => item.titleRef));
          const items = [...current.items, ...next.items.filter((item) => !seen.has(item.titleRef))];
          // An empty batch means the count was stale; stop asking for more.
          return { ...current, items, totalCount: next.items.length === 0 ? items.length : next.totalCount };
        });
      } catch {
        if (run === generation.current) setMoreFailed(true);
      } finally {
        if (run === generation.current) setLoadingMore(false);
      }
    })();
  }, [page, loadingMore, runtime]);

  usePageTitle(page?.library.slug === librarySlug ? page.library.name : null);
  const externalVideos = page?.externalVideos ?? [];
  const titleCount = (page?.totalCount ?? 0) + externalVideos.length;
  // The server gives the same answer for a library that is hidden from this viewer.
  if (!loading && !page && !error) return <PageNotFound body={t("There is nothing at this address. If you expected a library here, ask the person who runs this server to share it with you.")} />;
  return (
    <section className="library-catalog-page" ref={scope}>
      <header className="library-heading"><h1>{page?.library.name ?? t("Library")}</h1>
        {page && <span>{plural(titleCount, "{count} title", "{count} titles")}</span>}</header>
      {error ? <div className="error-card">{error}</div> : null}
      {loading ? (
        <BrowseSkeleton label={t("Loading titles")} />
      ) : !page ? null : (
        <>
        {externalVideos.length > 0 && <LibraryVideoLinks videos={externalVideos} />}
        <section aria-label={t("Browse library titles")}>
          {page.items.length > 0 ? (
            <LibraryBrowser key={page.library.slug} page={page} runtime={runtime} revision={catalogueRevision} scope={scope} onFiltering={setFiltering}
              onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: watchLaunchState(resume ? "resume" : "beginning") })} />
          ) : externalVideos.length > 0 ? null : (
            <EmptyCatalogState
              title={t("No titles here yet")}
              body={t("Once this library has browseable titles, they’ll show up here.")}
            />
          )}
          {!filtering ? <InfiniteLoader hasMore={hasMore} loading={loadingMore} failed={moreFailed}
            onLoadMore={loadMore} scope={scope} /> : null}
        </section>
        </>
      )}
    </section>
  );
}

function PlayerDiscoverPage({ runtime, favoritesOnly = false }: { runtime: VoltRuntimeLike; favoritesOnly?: boolean }) {
  const revision = useCatalogueRevision(runtime);
  return <DiscoverPage key={favoritesOnly ? "saved" : "discover"} runtime={runtime} favoritesOnly={favoritesOnly} revision={revision} />;
}

function PlayerTitlePage({ runtime }: { runtime: VoltRuntimeLike }) {
  const catalogueRevision = useCatalogueRevision(runtime);
  const { librarySlug = "", titleSlug = "" } = useParams();
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [title, setTitle] = useState<PlayerTitleDetail | null>(null);
  const [catalogue, setCatalogue] = useState<BrowseSelection[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const loadedRoute = useRef<string | null>(null);
  useEffect(() => {
    let active = true;
    runtime.setPlayerShellIdle();
    const route = `${librarySlug}/${titleSlug}`;
    // Focus and library events refresh data without unmounting an open trailer.
    // Only navigation to another title needs a replacement skeleton.
    if (loadedRoute.current !== route) {
      loadedRoute.current = route;
      setLoading(true); setTitle(null); setCatalogue([]);
    }
    setError(null);
    void runtime.loadPlayerTitle(librarySlug, titleSlug).then((data) => {
      if (active) setTitle((data as { playerTitle?: PlayerTitleDetail }).playerTitle ?? null);
    }).catch((reason) => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    void runtime.loadPlayerLibrary(librarySlug, { limit: 60, offset: 0 }).then((data) => {
      if (active) setCatalogue(((data as { playerLibrary?: PlayerLibraryPage }).playerLibrary?.items ?? [])
        .map((item) => ({ item, librarySlug })));
    }).catch(() => { /* Title details remain usable if suggestions cannot load. */ });
    return () => { active = false; };
  }, [librarySlug, runtime, titleSlug, catalogueRevision]);
  usePageTitle(title?.title);
  if (!loading && !title && !error) return <PageNotFound body={t("This title is no longer available in your library.")} />;
  return <div className="full-title-page">
    <BackLink className="back-link" aria-label={television ? t("Back") : t("Back to library")} to={playerLibraryRoute(librarySlug)}
      onClick={event => {
        if (television && (window.history.state?.idx ?? 0) > 0) { event.preventDefault(); navigate(-1); }
      }}><span aria-hidden="true">←</span><span className="back-link-label">{television ? t("Back") : t("Back to library")}</span></BackLink>
    {error ? <div className="error-card" role="alert">{error}</div> : null}
    {loading ? <BrowseSkeleton label={t("Loading title")} hero rows={1} /> : title ?
      <TitlePreview key={title.titleRef} initialDetail={title} fullPage
        selected={{ librarySlug, item: { ...title, runtimeMs: catalogue.find((entry) => entry.item.titleRef === title.titleRef)?.item.runtimeMs ?? null } }} catalogue={catalogue} runtime={runtime}
        onClose={() => navigate(playerLibraryRoute(librarySlug))}
        onSelect={(entry) => navigate(playerTitleRoute(entry.librarySlug, entry.item.titleSlug))}
        onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: watchLaunchState(resume ? "resume" : "beginning") })}
        playActions={title.kind === "MOVIE" ? <TitleActionRow
          bookmark={television && title.resumeEntry?.resumable ? title.resumeEntry : title.bookmark}
          playableRef={television ? titlePlayback(title)?.ref ?? null : title.playableRef} /> : television ? undefined :
          title.nextUpEntry || title.resumeEntry ? <div className="inline-form">
            {title.resumeEntry ? <WatchLaunchLink className="primary-button" playableRef={title.resumeEntry.playableRef} startMode="resume">{episodePlayLabel(title.resumeEntry.playableRef, {title}).replace(/^Play/, "Resume")}</WatchLaunchLink> : null}
            {title.nextUpEntry ? <WatchLaunchLink className={title.resumeEntry ? "secondary-button" : "primary-button"} playableRef={title.nextUpEntry.playableRef} startMode="beginning">{episodePlayLabel(title.nextUpEntry.playableRef, {title, fallback: t("Play next")})}</WatchLaunchLink> : null}
          </div> : undefined} /> : null}
  </div>;
}

function PlayerSeasonPage({ runtime }: { runtime: VoltRuntimeLike }) {
  const catalogueRevision = useCatalogueRevision(runtime);
  const { librarySlug = "", titleSlug = "", seasonSlug = "" } = useParams();
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const request = useRef(false);
  const seasonHero = useRef<HTMLDivElement>(null);
  const loadedRoute = useRef<string | null>(null);
  useEffect(() => () => { request.current = false; }, []);
  const [season, setSeason] = useState<PlayerSeasonDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!television || !season || seasonHero.current?.closest("[data-restoring-focus]")) return;
    if (document.activeElement === document.body || document.activeElement?.id === "browse-content")
      seasonHero.current?.querySelector<HTMLElement>(".primary-button")?.focus({ preventScroll: true });
  }, [season, television]);

  async function playEpisode(episode: PlayerSeasonDetail["episodes"][number]) {
    if (request.current) return;
    request.current = true;
    setError(null);
    try {
      const playback = await episodePlayback(runtime, episode);
      if (request.current) navigate(playerWatchRoute(playback.ref), { state: watchLaunchState(playback.resume ? "resume" : "beginning") });
    } catch { if (request.current) setError(t("Playback couldn’t start. Try again.")); }
    finally { request.current = false; }
  }

  useEffect(() => {
    let active = true;
    runtime.setPlayerShellIdle();
    // Returning to the window refreshes the season in place; only another season starts over.
    const route = `${librarySlug}/${titleSlug}/${seasonSlug}`;
    if (loadedRoute.current !== route) { loadedRoute.current = route; setSeason(null); setLoading(true); }
    setError(null);
    void runtime.loadPlayerSeason(librarySlug, titleSlug, seasonSlug).then((data) => {
      if (active) setSeason((data as { playerSeason?: PlayerSeasonDetail }).playerSeason ?? null);
    }).catch((reason) => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [librarySlug, runtime, seasonSlug, titleSlug, catalogueRevision]);

  usePageTitle(season ? `${season.title} – ${season.seasonTitle}` : null);
  if (!loading && !season && !error) return <PageNotFound body={t("This season is no longer available.")} />;
  return <PageSection title={episodeWords(season?.seasonTitle) || t("Season")} description={season?.title}>
    <BackLink className="back-link" to={playerTitleRoute(librarySlug, titleSlug)}>{`← ${t("Back to title")}`}</BackLink>
    {error ? <div className="error-card" role="alert">{error}</div> : null}
    {!season ? loading ? <BrowseSkeleton label={t("Loading episodes")} rows={1} /> : null : <div className="detail-stack season-page">
      <section className="season-hero">
        <BrowseArtwork url={season.backdropUrl ?? season.posterUrl} title={season.title} eager />
        <div className="season-copy" ref={seasonHero}><span className="eyebrow">{plural(season.episodes.length, "{count} episode", "{count} episodes")}</span>
          <h2>{season.title}</h2>{season.summary ? <p>{season.summary}</p> : null}
          <div className="preview-actions">
            {season.resumeEntry ? <WatchLaunchLink className="primary-button" playableRef={season.resumeEntry.playableRef} startMode="resume">{t("Resume {title}", { title: season.resumeEntry.playableTitle })}</WatchLaunchLink> : null}
            {season.nextUpEntry ? <WatchLaunchLink className={season.resumeEntry ? "secondary-button" : "primary-button"} playableRef={season.nextUpEntry.playableRef} startMode="beginning">{episodePlayLabel(season.nextUpEntry.playableRef, {entry: season.nextUpEntry, season, fallback: t("Play next")})}</WatchLaunchLink> :
              !season.resumeEntry && season.episodes[0] ? <WatchLaunchLink className="primary-button" playableRef={season.episodes[0].playableRef} startMode="beginning">{numberedPlayLabel(season.seasonNumber, season.episodes[0].episodeNumber)}</WatchLaunchLink> : null}
            {season.episodes.length ? <WatchedButton key={season.seasonSlug} runtime={runtime} whole="season" itemRefs={season.episodes.map(episodeItemRef)}
              played={season.episodes.every(episode => episode.userData?.played)} subject={episodeWords(season.seasonTitle)} /> : null}
            <DownloadButton key={`download:${season.seasonSlug}`} runtime={runtime} whole="season" itemRefs={season.episodes.map(episodeItemRef)}
              subject={`${season.title}, ${episodeWords(season.seasonTitle)}`} posterUrl={season.posterUrl} />
          </div>
        </div>
      </section>
      <Panel title={t("Episodes")}>
        {season.episodes.length ? <div className="episode-grid">{season.episodes.map((episode) =>
          <article className={`episode-card ${season.nextUpEntry?.playableRef === episode.playableRef ? "episode-card-next-up" : ""}`} key={episode.episodeId}>
            {television ? <button type="button" className="episode-art" data-browse-item={episode.playableRef}
              aria-label={`${episode.bookmark?.resumable ? t("Resume") : episode.userData?.played ? t("Play next after") : numberedPlayLabel(season.seasonNumber, episode.episodeNumber)} — ${episode.title}`}
              onClick={() => void playEpisode(episode)}>
              <BrowseArtwork url={episode.imageUrl} title={episode.title} /><span className="episode-play" aria-hidden="true">▶</span>
            </button> : <WatchLaunchLink className="episode-art" playableRef={episode.playableRef} startMode={episode.bookmark?.resumable ? "resume" : "beginning"}>
              <BrowseArtwork url={episode.imageUrl} title={episode.title} /><span className="episode-play" aria-label={`${numberedPlayLabel(season.seasonNumber, episode.episodeNumber)} — ${episode.title}`}>▶</span>
            </WatchLaunchLink>}
            <div className="episode-copy"><div className="episode-title"><strong><span>{episode.episodeNumber}. </span><span>{episode.title}</span></strong><small>{episode.runtimeMs ? formatRuntime(episode.runtimeMs) : ""}</small></div>
              {season.nextUpEntry?.playableRef === episode.playableRef ? <span className="eyebrow">{t("Next up")}</span> : null}
              {episode.summary ? <p>{episode.summary}</p> : null}
              {episode.bookmark ? <PlaybackProgressMeter positionMs={episode.bookmark.positionMs} runtimeMs={episode.runtimeMs} /> : null}
              {!television && <div className="card-actions">
                {episode.bookmark?.resumable ? <WatchLaunchLink className="primary-button" playableRef={episode.playableRef} startMode="resume">{t("Resume")}</WatchLaunchLink> : null}
                <WatchLaunchLink className="secondary-button" playableRef={episode.playableRef} startMode="beginning">{episode.bookmark?.resumable ? t("Play S{season} EP{episode} from beginning", { season: season.seasonNumber, episode: episode.episodeNumber }) : numberedPlayLabel(season.seasonNumber, episode.episodeNumber)}</WatchLaunchLink>
              </div>}
              <div className="episode-marks">
                <WatchedButton compact runtime={runtime} itemRefs={[episodeItemRef(episode)]} played={!!episode.userData?.played} subject={episode.title} />
                <RatingButton runtime={runtime} itemRef={episodeItemRef(episode)} rating={episode.userData?.personalRating} title={episode.title} />
                <AddToButton compact runtime={runtime} itemRef={episodeItemRef(episode)} title={episode.title} />
                <DownloadButton compact runtime={runtime} itemRefs={[episodeItemRef(episode)]} subject={episode.title} posterUrl={season.posterUrl} />
              </div>
            </div>
          </article>)}</div> : <EmptyCatalogState title={t("No episodes available")} body={t("Episodes will appear after this season has been added to your library.")} />}
      </Panel>
    </div>}
  </PageSection>;
}

function TitleActionRow({
  bookmark,
  playableRef,
}: {
  bookmark: PlaybackBookmark | null;
  playableRef: string | null;
}) {
  if (!playableRef) {
    return <div className="status-pill">{t("No playable source is currently available.")}</div>;
  }
  return (
    <div className="inline-form">
      {bookmark?.resumable ? (
        <WatchLaunchLink
          className="primary-button"
          playableRef={playableRef}
          startMode="resume"
        >
          {t("Resume at {time}", { time: formatRuntime(bookmark.positionMs) })}
        </WatchLaunchLink>
      ) : (
        <WatchLaunchLink
          className="primary-button"
          playableRef={playableRef}
          startMode="beginning"
        >
          {t("Play")}
        </WatchLaunchLink>
      )}
      {bookmark?.resumable ? <WatchLaunchLink
        className="secondary-button"
        playableRef={playableRef}
        startMode="beginning"
      >
        {t("Play from beginning")}
      </WatchLaunchLink> : null}
    </div>
  );
}

function NextUpCard({ entry }: { entry: PlayerNextUpEntry }) {
  return (
    <article className="catalog-card next-up-card">
      <BrowseArtwork url={entry.backdropUrl ?? entry.posterUrl} title={entry.title} />
      <span className="catalog-kicker">{t("Next up")}</span>
      <strong>{entry.playableTitle}</strong>
      <p>{entry.title}</p>
      <p>{episodeWords(entry.subtitle) || t("Ready to play")}</p>
      {entry.runtimeMs ? <p className="tech-value">{formatRuntime(entry.runtimeMs)}</p> : null}
      <div className="card-actions">
        <WatchLaunchLink
          className="primary-button"
          playableRef={entry.playableRef}
          startMode="beginning"
        >
          {episodePlayLabel(entry.playableRef, {entry, fallback: t("Play next")})}
        </WatchLaunchLink>
        <Link
          className="secondary-button"
          to={
            entry.seasonSlug
              ? playerSeasonRoute(entry.librarySlug, entry.titleSlug, entry.seasonSlug)
              : playerTitleRoute(entry.librarySlug, entry.titleSlug)
          }
        >
          {t("Details")}
        </Link>
      </div>
    </article>
  );
}

function PlaybackProgressMeter({
  positionMs,
  runtimeMs,
}: {
  positionMs: number;
  runtimeMs: number | null;
}) {
  if (!runtimeMs || runtimeMs <= 0) {
    return null;
  }
  const progress = Math.max(0, Math.min(100, (positionMs / runtimeMs) * 100));
  return (
    <div aria-hidden="true" className="progress-meter">
      <span className="progress-meter-fill" style={{ width: `${progress}%` }} />
    </div>
  );
}

function WatchLaunchLink({
  children,
  className,
  ariaLabel,
  ariaDescription,
  playableRef,
  startMode,
  browseIdentity,
  browsePrimary,
}: {
  children: ReactNode;
  className: string;
  ariaLabel?: string;
  ariaDescription?: string;
  playableRef: string;
  startMode: "resume" | "beginning";
  browseIdentity?: string;
  browsePrimary?: boolean;
}) {
  return (
    <Link
      className={className}
      aria-label={ariaLabel}
      aria-description={ariaDescription}
      data-browse-item={browseIdentity}
      data-browse-primary={browsePrimary || undefined}
      onClick={(event) => {
        if (!watchLaunchBlocked()) {
          return;
        }
        event.preventDefault();
        event.stopPropagation();
      }}
      state={watchLaunchState(startMode)}
      to={playerWatchRoute(playableRef)}
    >
      {children}
    </Link>
  );
}

// A replacement watch can mount before React finishes cleaning up the previous one.
const watchOwners = new WeakMap<VoltRuntimeLike, symbol>();

function ModernWatchPage({
  runtime,
  connection: _connection,
}: {
  runtime: VoltRuntimeLike;
  connection: ConnectionSnapshot;
}) {
  const { playableRef = "" } = useParams();
  const location = useLocation();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const launchState = (location.state as WatchLaunchState | null) ?? null;
  const requestedStartMode =
    launchState?.startMode === "beginning" || searchParams.get("from") === "beginning"
      ? "beginning"
      : "resume";
  const [controller, setController] = useState<PlaybackControllerSnapshot>(() =>
    runtime.playbackControllerSnapshot(),
  );
  const [loadError, setLoadError] = useState<string | null>(null);
  const [retryAttempt, setRetryAttempt] = useState(0);
  const request = useRef<{ key: string; promise: Promise<unknown>; settled: boolean } | null>(null);
  const adoptedNext = useRef<string | null>(null);
  const [readyKey, setReadyKey] = useState<string | null>(null);
  // Outlive a single episode: both are about the whole sitting.
  const autoplayStreak = useRef(0);
  const [sleepTimer, setSleepTimer] = useState<SleepTimer>(null);
  const entryId = searchParams.get("entry");
  const queue = usePlaylistQueue(runtime, searchParams.get("playlist"), entryId, playableRef);
  const activeWatchLoadKey = `${location.key}:${playableRef}:${requestedStartMode}:${retryAttempt}`;

  useEffect(() => {
    setController(runtime.playbackControllerSnapshot());
    const listenerId = runtime.subscribe((event) => {
      if (event.playbackControllerSnapshot) {
        setController(event.playbackControllerSnapshot);
      }
    });
    return () => runtime.unsubscribe(listenerId);
  }, [runtime]);

  useEffect(() => {
    if (!playableRef || watchLaunchBlocked()) return;
    let current = true;
    setLoadError(null);
    // A new location is an explicit playback request, even when the controller
    // retains the same title and bookmark from a session that has stopped.
    if (request.current?.key !== activeWatchLoadKey) {
      const snapshot = runtime.playbackControllerSnapshot();
      const alreadyStarted = adoptedNext.current === playableRef &&
        snapshot.playable?.playableRef === playableRef && snapshot.playback !== null;
      adoptedNext.current = null;
      const tracks = trackPreferences(runtime);
      const promise = alreadyStarted ? Promise.resolve(snapshot) : runtime.loadWatch(
        playableRef, requestedStartMode, startingQuality(runtime, initialQuality(runtime.authSnapshot().viewer?.profile.id)),
        ...(tracks ? [tracks] : []),
      );
      const operation = { key: activeWatchLoadKey, promise, settled: false };
      request.current = operation;
      void promise.then(() => { operation.settled = true; }, () => { operation.settled = true; });
    }
    void request.current.promise.then(
      () => { if (current) setReadyKey(activeWatchLoadKey); },
      error => { if (current) setLoadError(String(error)); },
    );
    return () => { current = false; };
  }, [activeWatchLoadKey, playableRef, requestedStartMode, runtime]);

  useEffect(() => {
    const owner = Symbol();
    watchOwners.set(runtime, owner);
    return () => {
      // Strict Mode replays mount effects; a replacement watch adopts ownership
      // before this microtask, and loadWatch handles the prior session itself.
      queueMicrotask(() => {
        if (watchOwners.get(runtime) !== owner) return;
        watchOwners.delete(runtime);
        if (runtime.playbackControllerSnapshot().phase !== "stopped" || !request.current?.settled) {
          void runtime.stopPlayback().catch(() => undefined);
        }
      });
    };
  }, [runtime]);

  const playable = readyKey === activeWatchLoadKey && controller.playable?.playableRef === playableRef
    ? controller.playable : null;
  const backHref =
    playable?.seasonSlug
      ? playerSeasonRoute(playable.library.slug, playable.titleSlug, playable.seasonSlug)
      : playable
        ? playerTitleRoute(playable.library.slug, playable.titleSlug)
        : PLAYER_HOME_ROUTE;

  const exitPlayback = () => {
    if (launchState?.autostart && (window.history.state?.idx ?? 0) > 0) navigate(-1);
    else navigate(backHref, { replace: true });
  };
  useEffect(() => {
    if (playable && controller.phase === "stopped" && !controller.playback) exitPlayback();
  }, [playable, controller.phase, controller.playback, backHref, launchState?.autostart, navigate]);

  useEffect(() => {
    if (playable) return;
    const back = (event: KeyboardEvent) => {
      if (!event.defaultPrevented && isTelevisionBackKey(event)) {
        event.preventDefault();
        if (!event.repeat) exitPlayback();
      }
    };
    window.addEventListener("keydown", back);
    return () => window.removeEventListener("keydown", back);
  }, [playable, backHref, launchState?.autostart, navigate]);

  if (!playable) {
    return (
      <div className="watch-shell">
        {loadError ? <PlaybackProblem message={loadError} onBack={exitPlayback}
          onRetry={() => { setLoadError(null); setRetryAttempt(attempt => attempt + 1); }} /> : <FullPageMessage
          title={t("Ready in a moment")}
          body={t("Preparing your film or episode…")}
        />}
      </div>
    );
  }

  return (
    <div className="watch-shell">
      <ModernWatchPlaybackSurface
        key={`${playable.playableRef}:${entryId ?? ""}`}
        queue={queue}
        backHref={backHref}
        controller={controller}
        loadError={loadError}
        autoplayStreak={autoplayStreak}
        sleepTimer={sleepTimer}
        onSleepTimer={setSleepTimer}
        onBack={exitPlayback}
        onOpen={(nextPlayableRef) => navigate(playerWatchRoute(nextPlayableRef), { replace: true, state: watchLaunchState("resume") })}
        onPrevious={() => {
          const entry = queue?.previous;
          const previousRef = queue ? entry?.playableRef : playable.previousPlayableRef;
          if (previousRef) navigate(entry && queue ? playlistWatchRoute(queue.playlistId, entry.id, previousRef) : playerWatchRoute(previousRef),
            { replace: true, state: watchLaunchState("resume") });
        }}
        onPlayNext={(nextPlayableRef) => {
          adoptedNext.current = nextPlayableRef;
          const entry = queue?.next?.playableRef === nextPlayableRef ? queue.next : null;
          navigate(entry && queue ? playlistWatchRoute(queue.playlistId, entry.id, entry.playableRef) : playerWatchRoute(nextPlayableRef), {
            replace: true,
            state: watchLaunchState("beginning"),
          });
        }}
        playable={playable}
        runtime={runtime}
      />
    </div>
  );
}

function ModernWatchPlaybackSurface({
  backHref,
  controller,
  loadError,
  autoplayStreak,
  sleepTimer,
  onSleepTimer,
  onBack,
  queue,
  onOpen,
  onPrevious,
  onPlayNext,
  playable,
  runtime,
}: {
  backHref: string;
  controller: PlaybackControllerSnapshot;
  loadError: string | null;
  /** Episodes started on their own since the viewer last touched anything. */
  autoplayStreak: { current: number };
  sleepTimer: SleepTimer;
  onSleepTimer: (timer: SleepTimer) => void;
  onBack: () => void;
  /** Opens another episode where the viewer left it. */
  onOpen: (playableRef: string) => void;
  onPrevious: () => void;
  onPlayNext: (playableRef: string) => void;
  /** The playlist being played, when there is one. */
  queue: PlaylistQueue | null;
  playable: PlayerPlayable;
  runtime: VoltRuntimeLike;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const requestedFocus = useRef<"transport" | "timeline" | null>("transport");
  const lastTvFocus = useRef<HTMLElement | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [tvOverlay, setTvOverlay] = useState<boolean | null>(null);
  const television = isTelevision(navigator.userAgent);
  const [simulateTv, setSimulateTv] = useState(false);
  const gamepad = useGamepadNavigation();
  const tvControls = television || simulateTv || gamepad;
  const [showDebug, setShowDebug] = useState(false);
  const [panel, setPanel] = useState<PlayerPanel | null>(null);
  const panelOpener = useRef<HTMLElement | null>(null);
  const tabbingRef = useRef(false);
  const menuOpen = settingsOpen || panel !== null;
  const [touchOnly] = useState(() => window.matchMedia?.("(hover: none)").matches ?? false);
  const [preferences, updatePreferences] = usePlayerPreferences(runtime);
  const accessToken = runtime.authSnapshot().access_token;
  const { toast, announce } = usePlayerToast();
  const [pictureFill, setPictureFill] = useState(false);
  const [stillWatching, setStillWatching] = useState(false);
  const [qualityPending, setQualityPending] = useState(false);
  const [waiting, setWaiting] = useState(false);
  // Show the title's blurred artwork until the first frame instead of the browser's poster.
  const [firstFrameFor, setFirstFrameFor] = useState<string | null>(null);
  const [qualityError, setQualityError] = useState<string | null>(null);
  const controlsHoveredRef = useRef(false);
  const controlsFocusedRef = useRef(false);
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [latePreparedSubtitle, setLatePreparedSubtitle] = useState<string | null>(null);
  const chromeHideTimerRef = useRef<number | null>(null);
  const lastStagePointerRef = useRef<{ x: number; y: number } | null>(null);
  const handledAutoplayRef = useRef<string | null>(null);
  const playback = controller.playback;
  const decision = controller.decision;
  const trackOptions = playback ?? decision;
  const selectedSubtitleTrack =
    (trackOptions?.subtitleTracks ?? []).find(
      (track) => track.streamIndex === controller.selectedSubtitleTrackIndex,
    ) ?? null;
  const activeSubtitleTrack =
    (trackOptions?.subtitleTracks ?? []).find(
      (track) =>
        track.streamIndex === controller.selectedSubtitleTrackIndex &&
        track.status !== "UNAVAILABLE" &&
        !track.requiresTranscode &&
        !!track.deliveryUrl,
    ) ?? null;
  const seek = useTvSeek(playable.playableRef, ms => runtime.seekTo(ms), () => announce(t("That part could not be loaded. Try again.")));
  const displayedTimelinePositionMs =
    seek.preview ?? controller.scrubPreviewPositionMs ?? controller.logicalPositionMs;
  const timelineMaxMs = Math.max(
    controller.logicalRuntimeMs ?? 0,
    displayedTimelinePositionMs,
    playback?.lease.requestedPositionMs ?? 0,
  );
  const bufferedUntilMs =
    controller.bufferedRanges.length > 0
      ? Math.max(...controller.bufferedRanges.map((range) => range.endMs))
      : controller.logicalPositionMs;
  const currentChapterIndex =
    controller.currentChapterIndex ??
    chapterIndexForPosition(playable.chapters ?? [], displayedTimelinePositionMs);
  const progressPercent =
    timelineMaxMs > 0 ? Math.max(0, Math.min(100, (displayedTimelinePositionMs / timelineMaxMs) * 100)) : 0;
  const bufferPercent =
    timelineMaxMs > 0 ? Math.max(0, Math.min(100, (bufferedUntilMs / timelineMaxMs) * 100)) : 0;
  const chromeVisible = tvControls ? tvOverlay ?? controller.chromeVisible : controller.chromeVisible;
  const centerControlsVisible = tvControls ? chromeVisible :
    controller.chromeVisible ||
    controller.playbackActionRequired ||
    controller.paused ||
    controller.phase === "starting" ||
    controller.phase === "seeking" ||
    controller.phase === "recovering" ||
    controller.phase === "failed";
  const terminalErrorMessage =
    loadError ?? (controller.error?.recoverable ? null : controller.error?.message ?? null);
  const loadingArt = useArtworkUrl(playable.backdropUrl || playable.posterUrl, accessToken);
  const nextUpEntry = controller.nextUpEntry;
  const detectedSegments = useMediaSegments(playable.itemId, accessToken);
  const mediaSegments = useMemo(
    () => detectedSegments.length > 0 ? detectedSegments : chapterSegments(playable.chapters), [detectedSegments, playable.chapters]);
  const activeSegment = activeSkippableSegment(mediaSegments, controller.logicalPositionMs);
  const nextUpCountdownSeconds =
    controller.nextUpCountdownMs != null ? Math.max(1, Math.ceil(controller.nextUpCountdownMs / 1000)) : null;

  useEffect(() => {
    handledAutoplayRef.current = null;
  }, [controller.playable?.playableRef]);

  const clearChromeHideTimer = useEffectEvent(() => {
    if (chromeHideTimerRef.current !== null) {
      window.clearTimeout(chromeHideTimerRef.current);
      chromeHideTimerRef.current = null;
    }
  });

  const scheduleChromeHide = useEffectEvent(() => {
    clearChromeHideTimer();
    if (
      !playback ||
      controller.paused ||
      seek.active() || menuOpen ||
      (!tvControls && (controller.chromePinned || controlsHoveredRef.current || controlsFocusedRef.current)) ||
      controller.phase === "failed" ||
      controller.phase === "stopped"
    ) {
      return;
    }
    chromeHideTimerRef.current = window.setTimeout(() => {
      if (tvControls && stageRef.current?.contains(document.activeElement) &&
          !document.activeElement?.closest(TV_OVERLAYS)) {
        stageRef.current.focus({ preventScroll: true });
      }
      if (tvControls) setTvOverlay(false);
      else void runtime.hideChrome();
    }, tvControls ? 4000 : 2400);
  });

  const showChrome = useEffectEvent(() => {
    if (tvControls) setTvOverlay(true);
    else runtime.showChrome();
    scheduleChromeHide();
  });

  const noteControlInteraction = showChrome;

  usePlaybackProgressSaver(runtime, controller);

  const { requestPlaybackStart, videoBindings, videoRef } = useWatchMediaBridge({
    controller,
    onPlaybackActivity: () => { if (tvControls) scheduleChromeHide(); else noteControlInteraction(); },
    runtime,
  });
  const [videoElement, setVideoElement] = useState<HTMLVideoElement | null>(null);
  useEffect(() => { setVideoElement(videoRef.current); });
  const seekForGroup = useCallback((positionMs: number) => runtime.seekTo(positionMs), [runtime]);
  useSyncPlayFollower({
    itemId: playable.itemId, video: videoElement, seekTo: seekForGroup,
    originMs: playback && playback.session.selectedMethod !== "DIRECT_FILE" ? playback.lease.mediaTimeOriginMs : 0,
    streamId: playback?.lease.id ?? null,
    requestedMs: playback?.lease.requestedPositionMs ?? 0,
  });
  useRemotePlayer({
    playable, controller, runtime, video: videoElement,
    start: requestPlaybackStart, onNext: () => void playNextFromController(), onExit: onBack,
  });
  const airPlay = useAirPlay(videoElement);
  const playOnTarget = async (target: RemoteTarget) => {
    const wasPlaying = !controller.paused && !controller.playbackActionRequired;
    if (wasPlaying) runtime.togglePause();
    try {
      await remote.play(target.id, {
        playableRef: playable.playableRef,
        positionMs: Math.max(0, Math.round(controller.logicalPositionMs)),
        audio: controller.selectedAudioTrackIndex ?? undefined,
        subtitle: controller.selectedSubtitleTrackIndex ?? -1,
        autoplayNext: controller.autoplayNextEnabled,
      });
    } catch (error) {
      if (wasPlaying) void requestPlaybackStart();
      throw error;
    }
    remote.connect(target);
    onBack();
  };

  const nativePlayer = Boolean(videoElement?.dataset.nativeVideo);
  useStoredVolume(nativePlayer || tvControls ? null : videoElement);
  const pictureInPicture = usePictureInPicture(tvControls ? null : videoElement);
  useSleepTimer(sleepTimer, () => {
    if (!controller.paused) runtime.togglePause();
    onSleepTimer(null);
    announce(t("Paused by the sleep timer"));
  });
  const changeQuality = async (quality: string) => {
    setQualityPending(true);
    setQualityError(null);
    try {
      await runtime.setPlaybackQuality(quality);
    } catch (error) {
      setQualityError(String(error));
      throw error;
    } finally {
      setQualityPending(false);
    }
  };
  useAdaptiveQuality({
    video: videoElement, controller, runtime,
    onChange: async (quality, direction) => {
      await changeQuality(quality);
      announce(direction === "down" ? t("Slow connection. Now playing in {quality}p", { quality }) : t("Connection improved. Now playing in {quality}p", { quality }));
    },
  });
  // The shown track belongs to the browser only in its own full-screen player on iPhones.
  useEffect(() => {
    if (!videoElement?.textTracks) return;
    const tracks = videoElement.textTracks;
    const sync = () => {
      const mode = (videoElement as WebkitVideo).webkitDisplayingFullscreen ? "showing" : "disabled";
      for (const track of Array.from(tracks)) if (track.mode !== mode) track.mode = mode;
    };
    sync();
    for (const type of ["addtrack", "change"]) tracks.addEventListener?.(type, sync);
    for (const type of ["webkitbeginfullscreen", "webkitendfullscreen"]) videoElement.addEventListener(type, sync);
    return () => {
      for (const type of ["addtrack", "change"]) tracks.removeEventListener?.(type, sync);
      for (const type of ["webkitbeginfullscreen", "webkitendfullscreen"]) videoElement.removeEventListener(type, sync);
    };
  }, [videoElement, activeSubtitleTrack?.deliveryUrl]);

  useEffect(() => {
    const video = videoRef.current as WebkitVideo | null;
    const changed = () => setFullscreen(document.fullscreenElement === stageRef.current || !!video?.webkitDisplayingFullscreen);
    document.addEventListener("fullscreenchange", changed);
    video?.addEventListener("webkitbeginfullscreen", changed);
    video?.addEventListener("webkitendfullscreen", changed);
    return () => {
      document.removeEventListener("fullscreenchange", changed);
      video?.removeEventListener("webkitbeginfullscreen", changed);
      video?.removeEventListener("webkitendfullscreen", changed);
    };
  }, []);

  const togglePlayback = useEffectEvent(() => {
    noteControlInteraction();
    if (controller.paused || controller.playbackActionRequired) {
      // Call play synchronously from the tap/key handler, not a later React effect.
      void requestPlaybackStart();
    } else {
      runtime.togglePause();
    }
  });

  const handleStagePointerMove = useEffectEvent((event: ReactMouseEvent<HTMLDivElement>) => {
    const nextPointer = {
      x: event.clientX,
      y: event.clientY,
    };
    const lastPointer = lastStagePointerRef.current;
    lastStagePointerRef.current = nextPointer;
    if (lastPointer === null) { showChrome(); return; }
    if (Math.hypot(nextPointer.x - lastPointer.x, nextPointer.y - lastPointer.y) < 4) {
      lastStagePointerRef.current = lastPointer;
      return;
    }
    // Moving keeps visible controls up, without another update for every pixel.
    if (chromeVisible) scheduleChromeHide();
    else showChrome();
  });

  // Repeated skips (holding an arrow, tapping +10 several times) preview on the
  // timeline and commit one seek, instead of restarting the stream for each press.
  const pendingSeekRef = useRef<{ targetMs: number; timer: number } | null>(null);
  const queueRelativeSeek = useEffectEvent((deltaMs: number) => {
    const pending = pendingSeekRef.current;
    const baseMs = pending?.targetMs ?? controller.scrubPreviewPositionMs ?? controller.logicalPositionMs;
    const upperMs = timelineMaxMs > 0 ? timelineMaxMs : Number.POSITIVE_INFINITY;
    const targetMs = Math.max(0, Math.min(upperMs, baseMs + deltaMs));
    if (pending) window.clearTimeout(pending.timer);
    void runtime.beginScrub(targetMs);
    pendingSeekRef.current = {
      targetMs,
      timer: window.setTimeout(() => {
        pendingSeekRef.current = null;
        void runtime.commitScrub();
      }, SEEK_COMMIT_DELAY_MS),
    };
  });
  useEffect(() => () => {
    if (pendingSeekRef.current) window.clearTimeout(pendingSeekRef.current.timer);
    pendingSeekRef.current = null;
  }, [playback?.session.id]);

  const playNextFromController = useEffectEvent(async () => {
    const tracks = trackPreferences(runtime);
    const snapshot = (await runtime.playNextPlayable(...(tracks ? [tracks] : []))) as PlaybackControllerSnapshot;
    const nextPlayableRef = snapshot.playable?.playableRef ?? null;
    if (nextPlayableRef) {
      onPlayNext(nextPlayableRef);
    }
  });

  const toggleFullscreen = useEffectEvent(() => {
    noteControlInteraction();
    void toggleVideoFullscreen(stageRef.current, videoRef.current)
      .catch(() => announce(t("Fullscreen isn't available yet. Start the video first, then try again.")));
  });

  const openNext = useEffectEvent(() => {
    noteControlInteraction();
    if (nextUpEntry) {
      void playNextFromController().catch(() => announce(queue ? t("The next title could not be started. Try again.") : t("The next episode could not be started. Try again.")));
    } else if (!queue && playable.nextPlayableRef) onOpen(playable.nextPlayableRef);
  });
  const openPrevious = onPrevious;
  const hasNext = Boolean(nextUpEntry || (!queue && playable.nextPlayableRef));
  const hasPrevious = Boolean(queue ? queue.previous : playable.previousPlayableRef);
  const nextLabel = queue ? t("Next title") : t("Next episode");
  const previousLabel = queue ? t("Previous title") : t("Previous episode");

  const retryPlayback = useEffectEvent((quality?: string) => {
    if (quality) clearAutomaticQuality(runtime);
    // Restarting a stream keeps this exact place; the saved bookmark can be a little behind.
    const restart = playback ? runtime.setPlaybackQuality(quality ?? controller.qualityPreference ?? "auto")
      : runtime.loadWatch(playable.playableRef, "resume", quality ?? controller.qualityPreference);
    void restart.then(() => { if (runtime.playbackControllerSnapshot().paused) runtime.togglePause(); })
      .catch(error => runtime.bridgePlaybackFatalError(String(error)));
  });

  const openPanel = useEffectEvent((next: PlayerPanel, opener?: HTMLElement | null) => {
    panelOpener.current = opener ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
    setSettingsOpen(false);
    setPanel(next);
    runtime.setChromePinned(true);
    noteControlInteraction();
  });
  const closePanel = useEffectEvent(() => {
    tabbingRef.current = false;
    setPanel(null);
    runtime.setChromePinned(controlsHoveredRef.current || controlsFocusedRef.current);
    const opener = panelOpener.current;
    if (opener?.isConnected && opener !== document.body) opener.focus({ preventScroll: true });
    else if (tvControls) focusTvControl("transport");
    showChrome();
  });

  const chooseSubtitle = useEffectEvent((track: PlaybackSubtitleTrackOption | null) => {
    noteControlInteraction();
    void runtime.setSubtitleTrack(track?.streamIndex ?? null)
      .catch(() => announce(t("Those subtitles could not be shown.")));
    // Remember the choice for the next title. Someone who only wants foreign lines
    // translated keeps that rule when they turn subtitles off once.
    if (!track) {
      if (preferences.subtitleMode === "always") updatePreferences({ subtitleMode: "off" });
      return;
    }
    updatePreferences({
      subtitleLanguage: languageKey(track.language) ?? preferences.subtitleLanguage,
      ...(preferences.subtitleMode === "off" ? { subtitleMode: track.isForced ? "foreign" as const : "always" as const } : {}),
    });
  });
  const chooseAudio = useEffectEvent((track: PlaybackAudioTrackOption) => {
    noteControlInteraction();
    void runtime.setAudioTrack(track.streamIndex).catch(() => announce(t("That audio track could not be played.")));
    const language = languageKey(track.language);
    if (language) updatePreferences({ audioLanguage: language });
  });
  const toggleSubtitles = useEffectEvent(() => {
    if (controller.selectedSubtitleTrackIndex !== null && controller.selectedSubtitleTrackIndex !== undefined) {
      chooseSubtitle(null);
      announce(t("Subtitles off"));
      return;
    }
    const available = (trackOptions?.subtitleTracks ?? []).filter(track => track.status !== "UNAVAILABLE" && !track.isForced);
    const wanted = languageKey(preferences.subtitleLanguage);
    const track = available.find(item => languageKey(item.language) === wanted && !item.requiresTranscode) ??
      available.find(item => !item.requiresTranscode) ?? available[0];
    if (!track) { announce(t("This title has no subtitles")); return; }
    chooseSubtitle(track);
    announce(t("Subtitles: {language}", { language: languageName(track.language) ?? track.title ?? t("on") }));
  });
  const offsetKey = playback && activeSubtitleTrack
    ? subtitleOffsetKey(playback.session.mediaSourceId, activeSubtitleTrack.streamIndex) : null;
  const subtitleOffsetMs = offsetKey ? preferences.subtitleOffsets[offsetKey] ?? 0 : 0;

  const changeVolume = useEffectEvent((delta: number) => {
    const video = videoRef.current;
    if (!video) return;
    const next = Math.max(0, Math.min(1, Math.round((video.muted ? delta > 0 ? delta : 0 : video.volume + delta) * 20) / 20));
    video.muted = next === 0;
    if (next > 0) video.volume = next;
    announce(next === 0 ? t("Muted") : t("Volume {percent}%", { percent: Math.round(next * 100) }));
  });
  const toggleMute = useEffectEvent(() => {
    const video = videoRef.current;
    if (!video) return;
    const silent = video.muted || video.volume === 0;
    if (silent && video.volume === 0) video.volume = 1;
    video.muted = !silent;
    noteControlInteraction();
  });
  const changeRate = useEffectEvent((direction: -1 | 1) => {
    const rate = stepPlaybackRate(controller.playbackRate, direction);
    void runtime.setPlaybackRate(rate);
    announce(rate === 1 ? t("Normal speed") : t("{rate}× speed", { rate }));
  });

  const skippedSegments = useRef(new Set<string>());
  useEffect(() => {
    if (preferences.skipIntros !== "always" || !activeSegment || (activeSegment.type !== "Intro" && activeSegment.type !== "Recap")) return;
    // Once each: going back into an intro on purpose has to work.
    const key = `${playable.playableRef}/${activeSegment.type}/${activeSegment.startMs}`;
    if (skippedSegments.current.has(key)) return;
    skippedSegments.current.add(key);
    void runtime.seekTo(activeSegment.endMs);
    announce(activeSegment.type === "Intro" ? t("Skipped the intro") : t("Skipped the recap"));
  }, [activeSegment, preferences.skipIntros, playable.playableRef]);

  useMediaSession({
    playable, controller, accessToken,
    actions: {
      play: () => { if (controller.paused || controller.playbackActionRequired) togglePlayback(); },
      pause: () => { if (!controller.paused) togglePlayback(); },
      stop: onBack,
      seekBy: queueRelativeSeek,
      seekTo: positionMs => { void runtime.seekTo(Math.round(positionMs)); },
      previous: hasPrevious ? openPrevious : null,
      next: hasNext ? openNext : null,
    },
  });

  const gestures = useVideoGestures({
    chromeVisible,
    onToggle: () => { if (settingsOpen) setSettingsOpen(false); else if (panel) closePanel(); else togglePlayback(); },
    onFullscreen: toggleFullscreen,
    onShow: showChrome,
    onHide: () => {
      if (settingsOpen) setSettingsOpen(false);
      else if (panel) closePanel();
      else if (!controller.paused) { clearChromeHideTimer(); runtime.hideChrome(); }
    },
    onSkip: direction => {
      queueRelativeSeek(direction * LONG_REWIND_MS);
      announce(direction < 0 ? t("10 seconds back") : t("10 seconds forward"));
    },
  });

  useEffect(() => {
    scheduleChromeHide();
    return () => clearChromeHideTimer();
  }, [
    menuOpen,
    seek.preview,
    chromeVisible,
    tvControls ? false : controller.chromePinned,
    controller.paused,
    controller.phase,
    playback?.session.id,
  ]);

  const focusTvControl = useEffectEvent((which: "timeline" | "transport") => {
    const selector = which === "timeline" ? ".watch-remote-timeline" : ".watch-center-button-primary";
    const target = stageRef.current?.querySelector<HTMLElement>(selector);
    if (target && centerControlsVisible) {
      target.focus({ preventScroll: true });
      requestedFocus.current = null;
    } else requestedFocus.current = which;
  });

  useLayoutEffect(() => {
    if (tvControls && centerControlsVisible && requestedFocus.current) focusTvControl(requestedFocus.current);
  }, [tvControls, centerControlsVisible, playable.playableRef]);

  useLayoutEffect(() => {
    if (tvControls && centerControlsVisible && lastTvFocus.current && !lastTvFocus.current.isConnected &&
        document.activeElement === document.body) focusTvControl("transport");
  }, [tvControls, centerControlsVisible, controller.nextUpVisible, activeSegment, terminalErrorMessage]);

  useLayoutEffect(() => {
    const menu = stageRef.current?.querySelector<HTMLDetailsElement>(".watch-settings[open]");
    if (tvControls && settingsOpen && menu) {
      menu.querySelector<HTMLElement>(".watch-controls-inline :is(button, select):not(:disabled)")?.focus({ preventScroll: true });
    }
  }, [tvControls, settingsOpen]);

  const stepFrame = useEffectEvent((direction: -1 | 1) => {
    const video = videoRef.current;
    if (!video) return;
    // Most video is 24 or 25 frames a second; browsers do not report the real rate.
    void runtime.seekTo(Math.max(0, controller.logicalPositionMs + direction * 41));
  });

  const handleTelevisionKey = useEffectEvent((event: KeyboardEvent, stage: HTMLElement): boolean => {
    const key = event.key;
    const current = document.activeElement instanceof HTMLElement ? document.activeElement : stage;
    const settings = stage.querySelector<HTMLDetailsElement>(".watch-settings[open]");
    const mediaSeek = key === "MediaRewind" || key === "MediaFastForward";
    const horizontal = key === "ArrowLeft" || key === "ArrowRight";
    const timeline = current.matches(".watch-remote-timeline");
    if (panel && !key.startsWith("Media")) {
      // The panel handles its own keys; this only catches focus that slipped out of it.
      if (isTelevisionBackKey(event)) {
        event.preventDefault();
        markTelevisionBackHandled();
        if (!event.repeat) closePanel();
      } else if (!current.closest(".player-panel")) {
        event.preventDefault();
        stage.querySelector<HTMLElement>(".player-panel-body button:not(:disabled)")?.focus({ preventScroll: true });
      }
      return true;
    }
    const overlay = current.closest<HTMLElement>(TV_OVERLAYS);
    if (overlay && (key === "Enter" || key.startsWith("Arrow"))) {
      if (key === "Enter") {
        if (event.repeat) event.preventDefault();
        return true;
      }
      const target = directionalTarget(current, Array.from(overlay.querySelectorAll<HTMLElement>("button:not(:disabled)")), key);
      if (target || overlay.matches(".playback-problem")) {
        event.preventDefault();
        target?.focus({ preventScroll: true });
        return true;
      }
    }
    if (isTelevisionBackKey(event)) {
      event.preventDefault();
      markTelevisionBackHandled();
      if (event.repeat) return true;
      if (seek.cancel()) {
        noteControlInteraction();
        focusTvControl("timeline");
      } else if (settings) {
        const menus = settings.querySelectorAll<HTMLDetailsElement>("details[open]");
        const menu = menus[menus.length - 1] ?? settings;
        menu.open = false;
        menu.querySelector("summary")?.focus({ preventScroll: true });
      } else if (centerControlsVisible) {
        stage.focus({ preventScroll: true });
        setTvOverlay(false);
      } else onBack();
      return true;
    }

    if (["MediaPlayPause", "MediaPlay", "MediaPause"].includes(key)) {
      event.preventDefault();
      if (!event.repeat && (key === "MediaPlayPause" ||
          (key === "MediaPlay") === (controller.paused || controller.playbackActionRequired))) {
        if (!centerControlsVisible) focusTvControl("transport");
        togglePlayback();
      }
      return true;
    }
    if (mediaSeek || horizontal && (!centerControlsVisible || timeline)) {
      event.preventDefault();
      if (!playback) return true;
      if (settings) settings.open = false;
      showChrome();
      focusTvControl("timeline");
      const direction = key === "MediaRewind" || key === "ArrowLeft" ? -1 : 1;
      seek.step(direction, event.repeat, controller.logicalPositionMs, controller.logicalRuntimeMs);
      return true;
    }
    if (key === "Enter") {
      if (event.repeat) { event.preventDefault(); return true; }
      if (!centerControlsVisible || !stage.contains(current) || current === stage) {
        event.preventDefault();
        focusTvControl("transport");
        togglePlayback();
      } else if (timeline) {
        event.preventDefault();
        seek.commit();
        noteControlInteraction();
      } else if (current.matches(".watch-center-button-primary")) {
        event.preventDefault();
        togglePlayback();
      } else if (current.matches("summary")) {
        event.preventDefault();
        current.click();
      }
      return true;
    }
    if (!["ArrowUp","ArrowDown","ArrowLeft","ArrowRight"].includes(key)) return false;
    if (settings && horizontal && current.matches("select,input")) return true;
    event.preventDefault();
    showChrome();
    if (!centerControlsVisible || !stage.contains(current) || current === stage) {
      focusTvControl(key === "ArrowUp" ? "timeline" : "transport");
      return true;
    }
    const focusScope = settings?.querySelector(".watch-controls-inline") ?? stage;
    const candidates = Array.from(focusScope.querySelectorAll<HTMLElement>(
      "button, summary, input, select, [role=slider]",
    )).filter(item => !item.matches(":disabled") && item.tabIndex >= 0 &&
      !(item.matches("summary") ? item.parentElement?.parentElement : item)?.closest("details:not([open])") &&
      getComputedStyle(item).visibility !== "hidden");
    let target = directionalTarget(current, candidates, key);
    if (!target && settings && !horizontal) {
      // The settings panel is a single column; some TV engines omit native select rectangles.
      target = candidates[candidates.indexOf(current) + (key === "ArrowUp" ? -1 : 1)];
    } else if (!target && !settings) {
      const transport = stage.querySelector<HTMLElement>(".watch-center-button-primary");
      const rail = stage.querySelector<HTMLElement>(".watch-remote-timeline");
      const options = stage.querySelector<HTMLElement>(".watch-settings > summary");
      if ((current === transport && key === "ArrowDown") || (current === options && key === "ArrowUp")) target = rail ?? undefined;
      if (timeline && key === "ArrowUp") target = transport ?? undefined;
      if ((timeline && key === "ArrowDown") || (current === transport && key === "ArrowRight")) target = options ?? undefined;
    }
    target?.focus({ preventScroll: true });
    if (settings) target?.scrollIntoView?.({ block: "nearest" });
    return true;
  });

  useEffect(() => {
    const handleShortcut = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      const stage = stageRef.current;
      if (event.key === "Tab") tabbingRef.current = true;
      if (tvControls && stage && handleTelevisionKey(event, stage)) return;
      if (panel) {
        if (event.key === "Escape") { event.preventDefault(); closePanel(); }
        return;
      }
      if (event.key === "Escape" && settingsOpen) {
        event.preventDefault();
        setSettingsOpen(false);
        tabbingRef.current = false;
        stage?.querySelector<HTMLElement>(".watch-settings > summary")?.focus({ preventScroll: true });
        return;
      }
      // A control keeps focus after a click, or once its menu closes. Space presses it
      // only when the viewer moved there with Tab; otherwise Space plays and pauses.
      const spacePauses = !tvControls && event.key === " " && !tabbingRef.current &&
        event.target instanceof HTMLElement && event.target.closest("button, summary") !== null &&
        !event.target.closest(".playback-problem, .watch-next-up-overlay, .watch-settings[open], [role='dialog']");
      if (!playback || (!spacePauses && shouldIgnorePlaybackShortcut(event)) ||
          (tvControls && event.target instanceof HTMLElement && event.target.closest("summary, a, .watch-settings[open]"))) {
        return;
      }
      const key = event.key;
      if (["Shift", "Tab", "Escape", "CapsLock"].includes(key)) return;
      noteControlInteraction();
      const command = key.length === 1 ? key.toLowerCase() : key;
      const commands: Record<string, () => void> = tvControls ? {} : {
        m: () => { toggleMute(); announce(videoRef.current?.muted ? t("Muted") : t("Sound on")); },
        f: toggleFullscreen,
        c: toggleSubtitles,
        p: () => { if (pictureInPicture.available) pictureInPicture.toggle(); },
        "?": () => openPanel("shortcuts"),
        ArrowUp: () => changeVolume(0.05),
        ArrowDown: () => changeVolume(-0.05),
        ...(event.shiftKey && hasNext ? { n: openNext } : {}),
        ...(controller.paused && !event.shiftKey ? { ",": () => stepFrame(-1), ".": () => stepFrame(1) } : {}),
      };
      if (commands[command]) {
        event.preventDefault();
        if (!event.repeat || command.startsWith("Arrow") || command === "," || command === ".") commands[command]();
        return;
      }
      if (/^[0-9]$/.test(key) && !tvControls && timelineMaxMs > 0) {
        event.preventDefault();
        void runtime.seekTo(Math.round(timelineMaxMs * Number(key) / 10));
        return;
      }
      if (key === " " || key.toLowerCase() === "k") {
        event.preventDefault();
        // Firefox presses the focused button when Space comes up, whatever happened on the way down.
        if (spacePauses) window.addEventListener("keyup", up => { if (up.key === " ") up.preventDefault(); }, { once: true, capture: true });
        if (event.repeat) return;
        togglePlayback();
        return;
      }
      if (key === "ArrowLeft") {
        event.preventDefault();
        queueRelativeSeek(-SHORT_REWIND_MS);
        return;
      }
      if (key === "ArrowRight") {
        event.preventDefault();
        queueRelativeSeek(SHORT_FORWARD_MS);
        return;
      }
      if (key.toLowerCase() === "j") {
        event.preventDefault();
        queueRelativeSeek(-LONG_REWIND_MS);
        return;
      }
      if (key.toLowerCase() === "l") {
        event.preventDefault();
        queueRelativeSeek(LONG_FORWARD_MS);
        return;
      }
      if (key === "Home") {
        event.preventDefault();
        void runtime.seekTo(0);
        return;
      }
      if (key === "End") {
        event.preventDefault();
        void runtime.seekTo(timelineMaxMs);
        return;
      }
      if (key === "PageUp" && currentChapterIndex > 0) {
        event.preventDefault();
        void runtime.seekToChapter(currentChapterIndex - 1);
        return;
      }
      if (
        key === "PageDown" &&
        currentChapterIndex >= 0 &&
        currentChapterIndex < playable.chapters.length - 1
      ) {
        event.preventDefault();
        void runtime.seekToChapter(currentChapterIndex + 1);
        return;
      }
      if (key === "<" || (event.shiftKey && key === ",")) {
        event.preventDefault();
        changeRate(-1);
        return;
      }
      if (key === ">" || (event.shiftKey && key === ".")) {
        event.preventDefault();
        changeRate(1);
      }
    };
    window.addEventListener("keydown", handleShortcut);
    const released = (event: KeyboardEvent) => {
      if (tvControls && ["ArrowLeft", "ArrowRight", "MediaRewind", "MediaFastForward"].includes(event.key)) seek.release();
    };
    window.addEventListener("keyup", released);
    return () => {
      window.removeEventListener("keyup", released);
      window.removeEventListener("keydown", handleShortcut);
    };
  }, [
    controller.playbackActionRequired,
    controller.playbackRate,
    centerControlsVisible,
    currentChapterIndex,
    onBack,
    playback,
    playable.chapters.length,
    runtime,
    timelineMaxMs,
    tvControls,
  ]);

  useEffect(() => {
    if (tvControls && document.activeElement === document.body) stageRef.current?.focus({ preventScroll: true });
  }, [tvControls]);

  useEffect(() => {
    const playableRef = controller.playable?.playableRef ?? null;
    if (
      !playableRef ||
      !controller.nextUpVisible ||
      controller.nextUpCountdownMs !== 0 ||
      !controller.autoplayNextEnabled ||
      controller.autoplayNextCanceled ||
      !controller.nextUpEntry
    ) {
      return;
    }
    if (handledAutoplayRef.current === playableRef) {
      return;
    }
    handledAutoplayRef.current = playableRef;
    if (sleepTimer === "episode") {
      onSleepTimer(null);
      runtime.dismissNextUpForCurrentPlayable();
      return;
    }
    if (autoplayStreak.current >= EPISODES_BEFORE_ASKING) {
      runtime.dismissNextUpForCurrentPlayable();
      setStillWatching(true);
      return;
    }
    autoplayStreak.current++;
    void playNextFromController().catch(() => announce(queue ? t("The next title could not be started. Try again.") : t("The next episode could not be started. Try again.")));
  }, [
    controller.autoplayNextCanceled,
    controller.autoplayNextEnabled,
    controller.nextUpCountdownMs,
    controller.nextUpEntry,
    controller.nextUpVisible,
    controller.playable?.playableRef,
    playNextFromController,
  ]);

  const playButton = (
    <button
      aria-label={
        controller.playbackActionRequired
          ? t("Start stream")
          : controller.paused
            ? t("Resume playback")
            : t("Pause playback")
      }
      className="watch-center-button watch-center-button-primary"
      onClick={() => togglePlayback()}
      type="button"
    >
      {controller.paused || controller.playbackActionRequired ? <WatchPlayGlyph /> : <WatchPauseGlyph />}
    </button>
  );
  const panelButton = (name: PlayerPanel, icon: "episodes" | "chapters" | "subtitles", label: string) => (
    <button className="watch-icon-button" type="button" aria-label={label} title={label} aria-haspopup="dialog" aria-expanded={panel === name}
      onClick={event => { if (panel === name) closePanel(); else openPanel(name, event.currentTarget); }}><PlayerIcon name={icon} /></button>
  );
  const adaptedQuality = automaticQuality(runtime, controller.qualityPreference);
  const shownQuality = adaptedQuality || controller.qualityPreference === "convert" ? "auto" : controller.qualityPreference ?? "auto";
  const lowerQuality = lowerStep(controller.qualityPreference ?? "auto", videoElement?.videoHeight ?? 0, null);

  return (
    <div
      ref={stageRef}
      className={`watch-stage volt-cinema${tvControls ? " watch-tv" : ""}${!chromeVisible ? " chrome-hidden" : ""}${pictureFill ? " picture-fill" : ""}`}
      tabIndex={tvControls ? -1 : undefined}
      onFocusCapture={event => { if (tvControls) lastTvFocus.current = event.target; }}
      onMouseMove={(event) => handleStagePointerMove(event)}
      onKeyDownCapture={() => { autoplayStreak.current = 0; }}
      onPointerDownCapture={() => { autoplayStreak.current = 0; }}
      onPointerDown={(event) => {
        lastStagePointerRef.current = {
          x: event.clientX,
          y: event.clientY,
        };
        // A tap on the picture decides for itself: it may be hiding the controls.
        if (event.pointerType !== "touch" || !(event.target instanceof HTMLVideoElement)) showChrome();
      }}
    >
      <div className={`watch-osd watch-osd-top ${chromeVisible ? "is-visible" : ""}`}>
        <div className="watch-osd-gradient" />
        <div className="watch-osd-content">
          {!tvControls && <Link className="watch-back-button" to={backHref} aria-label={t("Back to browse")} title={t("Back to browse")}>
            <PlayerIcon name="back" />
          </Link>}
          <div className="watch-title-stack">
            <h1><PlayerTitleIdentity key={playable.titleRef} playable={playable} runtime={runtime} /></h1>
            {playable.itemKind === "EPISODE" ? <>
              <p className="watch-episode-name">{playable.displayTitle}</p>
              {episodeCoordinates(playable) ? <p className="watch-episode-coordinates">{episodeCoordinates(playable)}</p> : null}
            </> : null}
          </div>

        </div>
      </div>

      <div className={`watch-video-stage${firstFrameFor !== playable.playableRef ? " is-loading" : ""}`}>
        {firstFrameFor !== playable.playableRef && (playable.backdropUrl || playable.posterUrl) ? (
          <div className="watch-loading-art" aria-hidden="true"
            style={loadingArt ? { backgroundImage: `url("${loadingArt}")` } : undefined} />
        ) : null}
        <video
          {...videoBindings}
          poster={TRANSPARENT_POSTER}
          onWaiting={() => setWaiting(true)}
          onPlaying={event => { setWaiting(false); setFirstFrameFor(playable.playableRef); videoBindings.onPlaying?.(event); }}
          autoPlay={!controller.paused}
          playsInline
          className="direct-player watch-video"
          x-webkit-airplay="allow"
          ref={videoRef}
          {...gestures}
          onVolumeChange={(event) => { setVolume(event.currentTarget.volume); setMuted(event.currentTarget.muted); }}
        >
          {activeSubtitleTrack?.deliveryUrl ? (
            <track
              // Another key loads the track again: it may have asked before the server had it ready.
              key={`${playback?.lease.id ?? "playback"}-${activeSubtitleTrack.streamIndex}-${latePreparedSubtitle === resolvePlaybackAssetUrl(activeSubtitleTrack.deliveryUrl)}`}
              kind="subtitles"
              label={subtitleTrackLabel(activeSubtitleTrack)}
              src={resolvePlaybackAssetUrl(activeSubtitleTrack.deliveryUrl)}
              srcLang={subtitleTrackLanguage(activeSubtitleTrack.language)}
            />
          ) : null}
        </video>
        <SubtitleLayer
          video={videoElement}
          url={activeSubtitleTrack?.deliveryUrl && !terminalErrorMessage ? resolvePlaybackAssetUrl(activeSubtitleTrack.deliveryUrl) : null}
          offsetMs={subtitleOffsetMs}
          preferences={preferences}
          controlsVisible={tvControls ? centerControlsVisible : controller.chromeVisible || controller.paused}
          fill={pictureFill}
          onPreparing={() => announce(t("Getting the subtitles ready…"))}
          onReadyAfterWait={setLatePreparedSubtitle}
          onError={() => announce(t("The subtitles could not be loaded."))}
        />
        {!menuOpen && <SkipSegmentButton
          segments={mediaSegments}
          positionMs={controller.logicalPositionMs}
          durationMs={controller.logicalRuntimeMs ?? null}
          hasNext={Boolean(nextUpEntry)}
          nextLabel={nextLabel}
          autoFocus={tvControls}
          onSeek={positionMs => { noteControlInteraction(); void runtime.seekTo(positionMs); }}
          onPlayNext={() => { noteControlInteraction(); void playNextFromController(); }}
        />}
        <div className="watch-center-overlay">
          {controller.nextUpVisible && nextUpEntry ? (
            <div className="watch-next-up-overlay" role="group" aria-label={stillWatching ? t("Still watching?") : t("Up next")}>
              <span className="catalog-kicker">{stillWatching ? t("Still watching?") : queue ? t("Up next in {name}", { name: queue.name }) : t("Up next")}</span>
              <strong>{nextUpEntry.playableTitle}</strong>
              {nextUpEntry.title && <p>{nextUpEntry.title}</p>}
              <p>
                {stillWatching ? t("Autoplay is waiting for you.") : controller.autoplayNextEnabled
                  ? controller.autoplayNextCanceled
                    ? queue ? t("Autoplay canceled for this title.") : t("Autoplay canceled for this episode.")
                    : nextUpCountdownSeconds !== null
                      ? t("Playing next in {seconds}s", { seconds: nextUpCountdownSeconds })
                      : t("Ready when you are.")
                  : t("Autoplay is off for this browser.")}
              </p>
              <div className="card-actions watch-next-up-actions">
                <button
                  className="primary-button"
                  onClick={() => {
                    noteControlInteraction();
                    void playNextFromController();
                  }}
                  type="button"
                >
                  {episodePlayLabel(nextUpEntry.playableRef, {entry: nextUpEntry, fallback: t("Play next")})}
                </button>
                {controller.autoplayNextEnabled && !controller.autoplayNextCanceled && controller.nextUpCountdownMs != null ? (
                  <button
                    className="secondary-button"
                    onClick={() => {
                      noteControlInteraction();
                      runtime.dismissNextUpForCurrentPlayable();
                    }}
                    type="button"
                  >
                    {t("Cancel autoplay")}
                  </button>
                ) : null}
              </div>
            </div>
          ) : null}
          {centerControlsVisible && !tvControls && !terminalErrorMessage ? (
            <div className="watch-center-transport">
              {(hasPrevious || hasNext) && <button aria-label={previousLabel} title={previousLabel} className="watch-center-button watch-center-button-small"
                type="button" disabled={!hasPrevious} onClick={openPrevious}><PlayerIcon name="previous" /></button>}
              <button
                aria-label={t("Rewind 10 seconds")}
                className="watch-center-button"
                onClick={() => {
                  noteControlInteraction();
                  queueRelativeSeek(-LONG_REWIND_MS);
                }}
                type="button"
              >
                <WatchSeekGlyph direction="backward" />
                <span className="watch-center-button-caption">10</span>
              </button>
              {playButton}
              <button
                aria-label={t("Forward 10 seconds")}
                className="watch-center-button"
                onClick={() => {
                  noteControlInteraction();
                  queueRelativeSeek(SHORT_FORWARD_MS);
                }}
                type="button"
              >
                <WatchSeekGlyph direction="forward" />
                <span className="watch-center-button-caption">10</span>
              </button>
              {(hasPrevious || hasNext) && <button aria-label={nextLabel} title={nextLabel} className="watch-center-button watch-center-button-small"
                type="button" disabled={!hasNext} onClick={openNext}><PlayerIcon name="next" /></button>}
            </div>
          ) : null}
          {!tvControls && controller.playbackActionRequired && !terminalErrorMessage ? (
            <button className="primary-button watch-start-prompt" type="button" onClick={() => togglePlayback()}>
              {t("Tap to play")}
            </button>
          ) : null}
          {!controller.paused && (waiting || controller.phase === "recovering" || controller.phase === "starting") && !terminalErrorMessage ?
            <span className="watch-loading" role="status" aria-label={t("Buffering")} /> : null}
          {terminalErrorMessage ? (
            <PlaybackProblem
              message={terminalErrorMessage}
              savedAt={controller.logicalPositionMs > 0 ? formatPlaybackClock(controller.logicalPositionMs) : null}
              onRetry={() => retryPlayback()}
              onLowerQuality={lowerQuality ? () => retryPlayback(lowerQuality) : undefined}
              onBack={onBack}
            />
          ) : null}
          <PlayerToast toast={toast} />
        </div>
      </div>

      <div className={`watch-osd watch-osd-bottom ${(tvControls ? centerControlsVisible : controller.chromeVisible || controller.paused || controller.playbackActionRequired) ? "is-visible" : ""}`}>
        <div className="watch-osd-gradient watch-osd-gradient-bottom" />
        <div className="watch-osd-content watch-osd-content-bottom"
          onMouseEnter={() => { if (!tvControls) { controlsHoveredRef.current = true; clearChromeHideTimer(); runtime.setChromePinned(true); } }}
          onMouseLeave={() => { if (!tvControls) { controlsHoveredRef.current = false; runtime.setChromePinned(menuOpen || controlsFocusedRef.current); scheduleChromeHide(); } }}
          onFocusCapture={event => { if (!tvControls && event.target.matches(":focus-visible")) { controlsFocusedRef.current = true; runtime.setChromePinned(true); } }}
          onBlurCapture={event => { if (!tvControls && !event.currentTarget.contains(event.relatedTarget)) { controlsFocusedRef.current = false; runtime.setChromePinned(menuOpen || controlsHoveredRef.current); scheduleChromeHide(); } }}
        >


          <ModernWatchRail
            remote={tvControls}
            bufferedPercent={bufferPercent}
            chapters={playable.chapters}
            currentPositionMs={displayedTimelinePositionMs}
            maxPositionMs={timelineMaxMs}
            previewMs={tvControls ? seek.preview : undefined}
            preview={positionMs => <>
              <SeekThumbnail itemId={playable.itemId} sourceId={playback?.session.mediaSourceId} positionMs={positionMs} runtime={runtime} />
              {positionMs !== null && playable.chapters.length > 1 && <span className="watch-seek-chapter">
                {chapterLabel(playable.chapters[chapterIndexForPosition(playable.chapters, positionMs)], chapterIndexForPosition(playable.chapters, positionMs))}
              </span>}
              {positionMs !== null && <output aria-label={t("Seek position")}>{formatPlaybackClock(positionMs)}</output>}
            </>}
            onCommit={(positionMs) => {
              noteControlInteraction();
              runtime.beginScrub(positionMs);
              runtime.updateScrub(positionMs);
              return runtime.commitScrub();
            }}
            progressPercent={progressPercent}
          />

          <div className="watch-transport-row">
            {!tvControls && <div className="watch-volume">
              <button className="watch-icon-button" type="button" aria-label={muted || volume === 0 ? t("Unmute") : t("Mute")}
                title={muted || volume === 0 ? t("Unmute") : t("Mute")} onClick={() => toggleMute()}><PlayerIcon name={muted || volume === 0 ? "muted" : "volume"} /></button>
              <div className="watch-volume-popup">
                <input aria-label={t("Volume")} type="range" min="0" max="1" step="0.05" value={muted ? 0 : volume} onChange={event => {
                  if (videoRef.current) { videoRef.current.volume = Number(event.currentTarget.value); videoRef.current.muted = false; }
                  noteControlInteraction();
                }} />
              </div>
            </div>}
            <div className="watch-transport-time">
              <strong>{formatPlaybackClock(displayedTimelinePositionMs)}</strong>
              <span>/ {formatPlaybackClock(timelineMaxMs)}</span>
              {timelineMaxMs > 0 && <span className="watch-ends-at">{t("Ends at {time}", { time: new Date(
                Date.now() + Math.max(0, timelineMaxMs - displayedTimelinePositionMs) / controller.playbackRate,
              ).toLocaleTimeString(locale(), { hour: "numeric", minute: "2-digit" }) })}</span>}
            </div>
            {tvControls && centerControlsVisible && <div className="watch-tv-transport">
              {(hasPrevious || hasNext) && <button className="watch-icon-button" type="button" aria-label={previousLabel} disabled={!hasPrevious}
                onClick={openPrevious}><PlayerIcon name="previous" /></button>}
              {playButton}
              {(hasPrevious || hasNext) && <button className="watch-icon-button" type="button" aria-label={nextLabel} disabled={!hasNext}
                onClick={openNext}><PlayerIcon name="next" /></button>}
            </div>}
            <div className="watch-action-cluster">
          {playable.itemKind === "EPISODE" && playable.seasonSlug && panelButton("episodes", "episodes", t("Episodes"))}
          {playable.chapters.length > 1 && panelButton("chapters", "chapters", t("Chapters"))}
          {playback && panelButton("tracks", "subtitles", t("Audio and subtitles"))}
          {!tvControls && <CastButton className="watch-icon-button" onPick={playOnTarget} airPlay={airPlay}
            onOpenChange={open => { runtime.setChromePinned(open || controlsHoveredRef.current || controlsFocusedRef.current); if (!open) scheduleChromeHide(); }} />}
          <details className="watch-settings" open={settingsOpen} onToggle={event => {
            const open = event.currentTarget.open; setSettingsOpen(open); if (open) setPanel(null); runtime.setChromePinned(open || controlsHoveredRef.current || controlsFocusedRef.current);
            if (!open) scheduleChromeHide();
            // A remote has no pointer: move focus into the menu it just opened.
            else if (tvControls) { const menu = event.currentTarget; window.requestAnimationFrame(() => menu.open && menu.querySelector<HTMLElement>(".watch-controls-inline :is(button, select):not(:disabled)")?.focus({ preventScroll: true })); }
          }}>
            <summary aria-label={t("Playback settings")} title={t("Playback settings")}><PlayerIcon name="settings" /></summary>
            <div className="watch-controls-inline">
              {tvControls && playback && controller.logicalPositionMs > 0 && <button type="button" className="watch-control-button" onClick={() => {
                noteControlInteraction(); void runtime.seekTo(0);
              }}>{t("Restart from beginning")}</button>}
              {playback && <label className="watch-inline-select"><span>{t("Speed")}</span>
                <select aria-label={t("Playback speed")} value={controller.playbackRate} onChange={event => {
                  noteControlInteraction(); void runtime.setPlaybackRate(Number(event.currentTarget.value));
                }}>{PLAYBACK_RATE_OPTIONS.map(rate => <option key={rate} value={rate}>{rate === 1 ? t("Normal") : `${rate}×`}</option>)}</select>
              </label>}
              <label className="watch-inline-select"><span>{t("Quality")}</span>
                <select aria-label={t("Playback quality")} value={shownQuality} disabled={!playback || qualityPending}
                  onChange={event => {
                    const quality = event.currentTarget.value;
                    clearAutomaticQuality(runtime);
                    noteControlInteraction();
                    void changeQuality(quality).catch(() => { /* Shown below the menu. */ });
                  }}>
                  <option value="auto">{adaptedQuality ? t("Auto · {quality}p for now", { quality: adaptedQuality }) : t("Auto · original quality")}</option>
                  <option value="direct">{t("Direct play")}</option>
                  <option value="2160">{t("Up to 4K · 40 Mbps")}</option>
                  <option value="1080">{t("Up to 1080p · 10 Mbps")}</option>
                  <option value="720">{t("Up to 720p · 4 Mbps")}</option>
                  <option value="480">{t("Up to 480p · 1.5 Mbps")}</option>
                </select>
              </label>
              <p className="watch-settings-note">{qualityPending ? t("Changing quality…") : t("Auto plays the original and steps down if your connection is slow.")}</p>
              {qualityError ? <p className="watch-settings-error" role="alert">{qualityError}</p> : null}

              {!nativePlayer && <label className="watch-inline-select"><span>{t("Picture")}</span>
                <select aria-label={t("Picture size")} value={pictureFill ? "fill" : "fit"} onChange={event => {
                  noteControlInteraction(); setPictureFill(event.currentTarget.value === "fill");
                }}><option value="fit">{t("Whole picture")}</option><option value="fill">{t("Fill the screen")}</option></select>
              </label>}
              <label className="watch-inline-select"><span>{t("Sleep")}</span>
                <select aria-label={t("Sleep timer")} value={sleepTimer === null ? "" : sleepTimer === "episode" ? "episode" : sleepTimer.minutes} onChange={event => {
                  noteControlInteraction(); onSleepTimer(sleepTimerFor(event.currentTarget.value));
                }}>
                  <option value="">{t("Off")}</option>
                  {nextUpEntry && <option value="episode">{queue ? t("End of this title") : t("End of this episode")}</option>}
                  {[15, 30, 45, 60, 90].map(minutes => <option key={minutes} value={minutes}>{t("In {minutes} minutes", { minutes })}</option>)}
                </select>
              </label>
              <WatchTogetherPanel itemId={playable.itemId} positionMs={controller.logicalPositionMs} title={playable.title} />
              {nextUpEntry ? (
                <button
                  className={`watch-control-button ${controller.autoplayNextEnabled ? "watch-control-button-primary" : ""}`}
                  onClick={() => {
                    noteControlInteraction();
                    void runtime.setAutoplayNextEnabled(!controller.autoplayNextEnabled);
                  }}
                  type="button"
                >
                  {controller.autoplayNextEnabled ? t("Autoplay on") : t("Autoplay off")}
                </button>
              ) : null}
              {!tvControls && !touchOnly && <button type="button" className="watch-control-button watch-shortcuts-button" onClick={() => {
                openPanel("shortcuts", stageRef.current?.querySelector<HTMLElement>(".watch-settings > summary"));
              }}>{t("Keyboard shortcuts")}</button>}
              <details className="watch-debug-options">
                <summary>{t("Debug options")}</summary>
                <label><input type="checkbox" checked={showDebug} onChange={event => setShowDebug(event.currentTarget.checked)} /> {t("Show playback statistics")}</label>
                {!television && <label><input type="checkbox" checked={simulateTv} onChange={event => setSimulateTv(event.currentTarget.checked)} /> {t("TV controls")}</label>}
                {showDebug ? <dl className="watch-debug-stats" aria-label={t("Playback statistics")}>
                  <dt>{t("Delivery")}</dt><dd>{playback?.session.selectedMethod ?? t("Preparing")}</dd>
                  <dt>{t("Resolution")}</dt><dd>{videoRef.current?.videoWidth ?? 0} × {videoRef.current?.videoHeight ?? 0}</dd>
                  <dt>{t("State")}</dt><dd>{controller.phase}</dd>
                  <dt>{t("Buffered")}</dt><dd>{Math.max(0, (bufferedUntilMs - controller.logicalPositionMs) / 1000).toFixed(1)} s</dd>
                  <dt>{t("Player")}</dt><dd>{controller.attachStrategy ?? t("Preparing")}</dd>
                  <dt>{t("Dropped frames")}</dt><dd>{videoRef.current?.getVideoPlaybackQuality?.().droppedVideoFrames ?? 0}</dd>
                  <dt>{t("Decision")}</dt><dd>{decision?.reasonCodes.join(", ") || t("Compatible source")}</dd>
                </dl> : null}
              </details>
            </div>
          </details>
              {pictureInPicture.available && <button className="watch-icon-button watch-pip-button" type="button" aria-pressed={pictureInPicture.active}
                aria-label={t("Picture in picture")} title={t("Picture in picture")} onClick={() => { noteControlInteraction(); pictureInPicture.toggle(); }}>
                <PlayerIcon name="pip" /></button>}
              {!tvControls && <button className="watch-icon-button" type="button" aria-label={fullscreen ? t("Exit fullscreen") : t("Fullscreen")}
                title={fullscreen ? t("Exit fullscreen") : t("Fullscreen")} onClick={() => toggleFullscreen()}><PlayerIcon name={fullscreen ? "restore" : "fullscreen"} /></button>}
            </div>
          </div>
        </div>
      </div>
      {panel === "tracks" && <TracksPanel
        audioTracks={trackOptions?.audioTracks ?? []}
        subtitleTracks={trackOptions?.subtitleTracks ?? []}
        selectedAudio={controller.selectedAudioTrackIndex}
        selectedSubtitle={selectedSubtitleTrack?.streamIndex ?? null}
        preferences={preferences}
        offsetMs={subtitleOffsetMs}
        onAudio={chooseAudio}
        onSubtitle={chooseSubtitle}
        onPreferences={updatePreferences}
        onOffset={offsetMs => {
          if (offsetKey) updatePreferences({ subtitleOffsets: withSubtitleOffset(preferences.subtitleOffsets, offsetKey, offsetMs) });
        }}
        onClose={closePanel}
        search={
              <RemoteSubtitleSearch
                itemId={playable.itemId}
                accessToken={runtime.authSnapshot().access_token}
                onAdded={async () => {
                  // Re-negotiating playback picks up the new subtitle track.
                  await runtime.setPlaybackQuality(controller.qualityPreference ?? "auto").catch(() => undefined);
                }}
              />
        }
      />}
      {panel === "episodes" && <EpisodesPanel playable={playable} runtime={runtime} onChoose={onOpen} onClose={closePanel} />}
      {panel === "chapters" && <ChaptersPanel chapters={playable.chapters} currentIndex={currentChapterIndex} label={chapterLabel}
        clock={formatPlaybackClock} onClose={closePanel} onChoose={index => { void runtime.seekToChapter(index); closePanel(); }} />}
      {panel === "shortcuts" && <ShortcutsPanel onClose={closePanel} />}
    </div>
  );
}

export function ModernWatchRail({ remote = false, bufferedPercent, chapters, currentPositionMs, maxPositionMs, onCommit, preview, previewMs, progressPercent }: {
  /** What to show above a place on the timeline; null while nothing is pointed at. */
  preview?: (positionMs: number | null) => ReactNode;
  /** The place a remote is seeking to. Pointers set their own. */
  previewMs?: number | null;
  remote?: boolean; bufferedPercent: number; chapters: PlayerChapter[]; currentPositionMs: number; maxPositionMs: number;
  onCommit: (positionMs: number) => Promise<unknown>; progressPercent: number;
}) {
  const shellRef = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const draftRef = useRef<number | null>(null);
  const committing = useRef(false);
  const [draft, setDraft] = useState<number | null>(null);
  const [proximity, setProximity] = useState(0);
  const [hover, setHover] = useState<number | null>(null);
  const update = (position: number) => { draftRef.current = position; setDraft(position); };
  const pointerPosition = (clientX: number) => {
    const rect = shellRef.current!.getBoundingClientRect();
    return Math.round(Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width))) * maxPositionMs);
  };
  const commit = () => {
    if (committing.current || draftRef.current === null) return;
    const position = draftRef.current;
    committing.current = true;
    void onCommit(position).finally(() => {
      committing.current = false;
      if (!dragging.current && draftRef.current === position) { draftRef.current = null; setDraft(null); }
    }).catch(() => {});
  };
  const percent = draft === null ? progressPercent : maxPositionMs > 0 ? draft / maxPositionMs * 100 : 0;
  const shownPreview = previewMs ?? draft ?? (remote ? null : hover);
  return <div ref={shellRef} className="watch-rail-shell" style={{ "--watch-rail-proximity": proximity } as CSSProperties}
    onPointerEnter={() => setProximity(1)} onPointerLeave={() => { setHover(null); if (!dragging.current) setProximity(0); }}
    onPointerMove={event => { if (event.pointerType !== "touch" && maxPositionMs > 0) setHover(pointerPosition(event.clientX)); }}>
    {preview && <div className="watch-seek-preview" hidden={shownPreview === null}
      style={{ "--seek-at": `${shownPreview === null || maxPositionMs <= 0 ? 0 : shownPreview / maxPositionMs * 100}%` } as CSSProperties}>{preview(shownPreview)}</div>}
    <div className="watch-rail-track">
      <div className="watch-rail-buffer" style={{ width: `${bufferedPercent}%` }} />
      <div className="watch-rail-progress" style={{ width: `${percent}%` }} />
      {maxPositionMs > 0 ? chapters.filter(({ startPositionMs }) => startPositionMs > 0 && startPositionMs < maxPositionMs - 1000).map((chapter, index) => <span aria-hidden="true" className="watch-rail-marker"
        key={`${chapter.startPositionMs}-${index}`} style={{ left: `${Math.max(0,Math.min(100,chapter.startPositionMs/maxPositionMs*100))}%` }} />) : null}
      <div className="watch-rail-thumb" style={{ left: `${percent}%` }} />
    </div>
    {remote ? <div className="watch-remote-timeline" role="slider" tabIndex={0} aria-label={t("Playback timeline")}
      aria-valuemin={0} aria-valuemax={maxPositionMs} aria-valuenow={currentPositionMs}
      aria-valuetext={formatPlaybackClock(currentPositionMs)} /> : <input aria-label={t("Playback timeline")} className="watch-rail-input" type="range" min={0} max={Math.max(1,maxPositionMs)} step={1000}
      disabled={maxPositionMs <= 0 || committing.current} value={draft ?? currentPositionMs}
      onPointerDown={event => {
        if (event.button !== 0) return;
        event.preventDefault(); event.currentTarget.focus(); event.currentTarget.setPointerCapture(event.pointerId);
        dragging.current = true; setProximity(1); update(pointerPosition(event.clientX));
      }}
      onPointerMove={event => { if (dragging.current) update(pointerPosition(event.clientX)); }}
      onPointerUp={event => {
        if (!dragging.current) return;
        update(pointerPosition(event.clientX)); dragging.current = false;
        event.currentTarget.releasePointerCapture(event.pointerId); setProximity(0); commit();
      }}
      onPointerCancel={() => { dragging.current = false; draftRef.current = null; setDraft(null); setProximity(0); }}
      onInput={event => { if (!dragging.current) update(Number(event.currentTarget.value)); }}
      onChange={event => { if (!dragging.current) update(Number(event.currentTarget.value)); }}
      onMouseUp={() => { if (!dragging.current) commit(); }}
      onBlur={() => { if (!dragging.current) commit(); }}
      onKeyUp={event => { if (["ArrowLeft","ArrowRight","ArrowUp","ArrowDown","Home","End","PageUp","PageDown"].includes(event.key)) commit(); }} />}
  </div>;
}

function WatchPlayGlyph() {
  return (
    <svg aria-hidden="true" className="watch-glyph" viewBox="0 0 24 24">
      <path d="M8 6.25v11.5a.75.75 0 0 0 1.13.65l8.9-5.75a.75.75 0 0 0 0-1.3l-8.9-5.75A.75.75 0 0 0 8 6.25Z" />
    </svg>
  );
}

function WatchPauseGlyph() {
  return (
    <svg aria-hidden="true" className="watch-glyph" viewBox="0 0 24 24">
      <path d="M7.5 5.5a1 1 0 0 1 1 1v11a1 1 0 1 1-2 0v-11a1 1 0 0 1 1-1Zm9 0a1 1 0 0 1 1 1v11a1 1 0 1 1-2 0v-11a1 1 0 0 1 1-1Z" />
    </svg>
  );
}

function WatchSeekGlyph({ direction }: { direction: "backward" | "forward" }) {
  const transform = direction === "backward" ? "translate(24 0) scale(-1 1)" : undefined;
  return (
    <svg aria-hidden="true" className="watch-glyph watch-glyph-seek" viewBox="0 0 24 24">
      <g transform={transform} fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
        <path d="M19.4 7.6A9 9 0 1 0 21 12.8M20 3v5h-5" />
      </g>
    </svg>
  );
}


function stepPlaybackRate(currentRate: number, direction: -1 | 1): number {
  const currentIndex = PLAYBACK_RATE_OPTIONS.findIndex((option) => option === currentRate);
  const baseIndex = currentIndex >= 0 ? currentIndex : PLAYBACK_RATE_OPTIONS.indexOf(1);
  const nextIndex = Math.max(
    0,
    Math.min(PLAYBACK_RATE_OPTIONS.length - 1, baseIndex + direction),
  );
  return PLAYBACK_RATE_OPTIONS[nextIndex];
}

function EmptyCatalogState({ title, body }: { title: string; body: string }) {
  return (
    <div className="empty-note">
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  );
}

function PageSection({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <section className="page-section">
      <div className="page-heading">
        <span className="eyebrow">VOLT</span>
        <h1>{title}</h1>
        {description ? <p>{description}</p> : null}
      </div>
      {children}
    </section>
  );
}

function Panel({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="panel">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

function chapterIndexForPosition(chapters: PlayerChapter[], positionMs: number): number {
  if (chapters.length === 0) {
    return -1;
  }
  for (let index = chapters.length - 1; index >= 0; index -= 1) {
    if (positionMs >= chapters[index].startPositionMs) {
      return index;
    }
  }
  return 0;
}

function chapterLabel(chapter: PlayerChapter, index: number): string {
  return chapter.title?.trim() || t("Chapter {number}", { number: index + 1 });
}

function shouldIgnorePlaybackShortcut(event: KeyboardEvent): boolean {
  if (event.altKey || event.ctrlKey || event.metaKey) {
    return true;
  }
  const target = event.target;
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  if (target.isContentEditable || target.closest("textarea, select")) return true;
  if (target.closest("button, summary, a")) return event.key === " " || event.key === "Enter";
  const input = target.closest("input");
  if (!input) return false;
  // Arrows on the timeline skip like everywhere else; the volume slider keeps its own.
  return input.type !== "range" || (!input.matches(".watch-rail-input") && event.key.startsWith("Arrow"));
}

function FullPageMessage({ title, body }: { title: string; body: string }) {
  return (
    <div className="sign-in-page">
      <div className="auth-card">
        <span className="eyebrow">VOLT</span>
        <h1>{title}</h1>
        <p>{body}</p>
      </div>
    </div>
  );
}


