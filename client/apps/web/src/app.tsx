import chargedPlay from "../../../../resources/brand/volt-mark.svg";
import { SyncPlayNavigator, useSyncPlayFollower, WatchTogetherPanel } from "./sync-play";
import { SkipSegmentButton, useMediaSegments } from "./skip-segments";
import { RemoteSubtitleSearch } from "./remote-subtitles";
import { LinkDevicePage, QUICK_CONNECT_ROUTE } from "./auth/quick-connect";
import { MusicPage } from "./music-page";
import { GamesPage } from "./games-page";
import { LibraryBrowser } from "./library-browser";
import { InfiniteLoader, YouTubeShelf } from "./library-extras";
import { GuideReminderAlerts } from "./guide-reminders";
import {LiveTvNavigation, LiveTvRoute, useLiveTvEnabled} from "./live-tv";
import { usePlaybackProgressSaver } from "./playback-progress";
import { isTelevisionBackKey } from "./device";
import { TrailerButton } from "./trailer";
import { BrowseNavigationSupport } from "./navigation";
import {
  CSSProperties,
  FormEvent,
  MouseEvent as ReactMouseEvent,
  ReactNode,
  startTransition,
  useCallback,
  useEffect,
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
  PLAYER_WATCH_ROUTE,
  audioTrackLabel,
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
  subtitleTrackOptionLabel,
  isMusicLibrary,
} from "@volt/web-foundation";
import { episodePlayLabel, numberedPlayLabel } from "./episode-label";
import { BrowseArtwork, BrowseIcon, BrowseShelf } from "./browse";
import { BrowseSkeleton } from "./loading";
import { ExpandableTitles, TitleFacts, TitleIdentity, TitlePreview, type BrowseSelection, type RichTitle } from "./title-preview";
import { DiscoveryShelves, DiscoveryTypePage, CollectionsPage, reportInteraction } from "./recommendations";
import voltMark from "../../../packages/web-ui/assets/volt-transparent.png";
import { useWatchMediaBridge } from "./watch-media-bridge";
import { toggleVideoFullscreen, type WebkitVideo } from "./native-playback";
import { episodeCoordinates, isTelevision, PlayerIcon, PlayerTitleIdentity } from "./player-controls";
import { DiscoverPage } from "./discover-page";
import {
  TELEVISION_CHROME_HIDE_MS,
  TelevisionBuffering,
  TelevisionNextUp,
  TelevisionPlaybackError,
  TelevisionSeekHints,
  TelevisionSeekPreview,
  TelevisionTracksPanel,
  clock as televisionClock,
  introChapterAt,
  remainingLabel,
  useTelevisionPlaybackKeys,
} from "./tv-playback";
import { SettingsPage, initialQuality } from "./settings-page";
import { AuthFlow } from "./auth/auth-flow";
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
const PLAYBACK_RATE_OPTIONS = [0.5, 0.75, 1, 1.25, 1.5, 2];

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
        <AppRoutes state={state} />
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
  if (!state.ready || !state.runtime) {
    return <BrowseSkeleton label="Loading Volt" hero />;
  }

  const effectiveAuth = state.auth;

  return (
    <>{effectiveAuth.viewer && <GuideReminderAlerts key={effectiveAuth.viewer.profile.id} profile={effectiveAuth.viewer.profile.id} />}<SyncPlayNavigator accessToken={effectiveAuth.is_authenticated ? effectiveAuth.access_token : null} /><Routes>
      <Route
        path={PLAYER_SIGN_IN_ROUTE}
        element={<AuthFlow runtime={state.runtime} auth={effectiveAuth} />}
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
    </Routes></>
  );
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
    <div key={auth.viewer?.profile.id} className={`app-shell browse-shell${location.pathname.replace(/\/$/, "") === PLAYER_ROOT_ROUTE ? " is-home" : ""}${/^\/player\/[^/]+\/[^/]+/.test(location.pathname) && !location.pathname.startsWith("/player/browse/") ? " is-title" : ""}`}>
      <a className="browse-skip-link" href="#browse-content">Skip to content</a>
      <Sidebar auth={auth} connection={connection} runtime={runtime} liveTvEnabled={liveTvEnabled} />
      <nav className="browse-side-rail" aria-label="Browse shortcuts">
        <Link to={PLAYER_HOME_ROUTE} aria-current={location.pathname.replace(/\/+$/, "") === PLAYER_HOME_ROUTE ? "page" : undefined} aria-label="Home dashboard" title="Home"><BrowseIcon name="home" /><small>Home</small></Link>
        <Link to="/player/discover?view=libraries" aria-current={location.pathname === "/player/discover" && location.search.includes("view=libraries") ? "page" : undefined} aria-label="Browse libraries" title="Library"><BrowseIcon name="library" /><small>Library</small></Link>
        {liveTvEnabled || location.pathname === "/player/live-tv" ? <Link to="/player/live-tv" aria-current={location.pathname === "/player/live-tv" ? "page" : undefined} title="Live TV"><BrowseIcon name="live" /><small>Live TV</small></Link> : null}
        <Link to="/player/discover" aria-current={location.pathname === "/player/discover" && (!location.search || location.search.startsWith("?q=")) ? "page" : undefined} aria-label="Search titles" title="Search"><BrowseIcon name="search" /><small>Search</small></Link>
        <Link to="/player/my-list" aria-current={location.pathname === "/player/my-list" ? "page" : undefined} aria-label="Saved titles" title="My List"><BrowseIcon name="heart" /><small>My List</small></Link>
      </nav>
      <main className="main-column" id="browse-content" tabIndex={-1}>
        <Header auth={auth} connection={connection} />
        <div className="page-wrap">
          <Routes>
            <Route path="/" element={<Navigate to={PLAYER_HOME_ROUTE} replace />} />
            <Route path={PLAYER_ROOT_ROUTE} element={<PlayerHomePage runtime={runtime} auth={auth} />} />
            <Route path="/player/discover" element={<PlayerDiscoverPage runtime={runtime} />} />
            <Route path="/player/browse/:mediaKind" element={<DiscoveryTypePage runtime={runtime} revision={catalogueRevision} />} />
            <Route path="/player/collections" element={<CollectionsPage runtime={runtime} />} />
            <Route path="/player/my-list" element={<PlayerDiscoverPage runtime={runtime} favoritesOnly />} />
            <Route path="/player/music" element={<></>} />
            <Route path="/player/games" element={<GamesPage auth={auth} />} />
            <Route path="/player/live-tv" element={<LiveTvRoute runtime={runtime} />} />
            <Route path="/player/settings" element={<SettingsPage runtime={runtime} auth={auth} />} />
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
              element={
                <FullPageMessage
                  title="Not found"
                  body="That player route does not exist."
                />
              }
            />
          </Routes>
          <MusicPage auth={auth} visible={location.pathname.replace(/\/$/, "") === "/player/music"} />
        </div>
      </main>
    </div>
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
  if (!auth.is_authenticated) {
    return (
      <Navigate
        to={PLAYER_SIGN_IN_ROUTE}
        replace
        state={{ from: `${location.pathname}${location.search}` }}
      />
    );
  }
  return <ModernWatchPage runtime={runtime} connection={connection} />;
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
  const [types, setTypes] = useState<{movies:number;shows:number;anime:number}>({movies:0,shows:0,anime:0});
  const catalogueRevision = useCatalogueRevision(runtime);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const profileRef = useRef<HTMLDetailsElement>(null);
  const phone = usePhoneLayout();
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
    void (async () => {
      try {
        const data = await runtime.loadDiscoveryNavigation() as { discoveryNavigation: {movies:number;shows:number;anime:number} };
        if (active) { setTypes(data.discoveryNavigation); setError(null); }
      } catch {
        if (active) setError("Browse categories couldn’t load.");
      }
    })();
    return () => { active = false; };
  }, [catalogueRevision, runtime, retry]);

  // Links to pages that would only repeat another link (Library when Movies,
  // Shows and Music already reach every library) or show an empty page
  // (Collections before any exist) stay out of the menu. Checked after the
  // page's own content has loaded, since runtime calls run one at a time.
  const [extras, setExtras] = useState({ otherLibraries: false, collections: false });
  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(() => {
      void runtime.loadPlayerLibraries().then(data => {
        const libraries = (data as { playerLibraries?: { kind?: string; isMusic?: boolean }[] }).playerLibraries ?? [];
        const other = libraries.some(library => !isMusicLibrary(library) && !["MOVIES", "SERIES"].includes(library.kind?.toUpperCase() ?? ""));
        if (active) setExtras(current => ({ ...current, otherLibraries: other }));
      }).catch(() => { if (active) setExtras(current => ({ ...current, otherLibraries: true })); });
      void runtime.loadCollections().then(data => {
        const count = (data as { collections?: unknown[] }).collections?.length ?? 0;
        if (active) setExtras(current => ({ ...current, collections: count > 0 }));
      }).catch(() => { if (active) setExtras(current => ({ ...current, collections: true })); });
    }, SIDEBAR_EXTRAS_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [catalogueRevision, runtime]);
  const onLibraries = location.pathname === "/player/discover" && location.search.includes("view=libraries");
  const showLibraryLink = extras.otherLibraries || onLibraries || types.movies + types.shows + types.anime === 0;
  const showCollectionsLink = extras.collections || location.pathname === "/player/collections";

  const adminRoute = isTelevision(navigator.userAgent) ? null : firstAllowedAdminRoute(auth);

  return (
    <aside className="sidebar">
      <Link to={PLAYER_HOME_ROUTE} className="browse-brand" aria-label="Volt home">
        <img className="charged-play" src={chargedPlay} alt="" /><span>VOLT</span>
      </Link>
      <nav className="nav-list" aria-label="Main navigation">
        <Link className="nav-link sidebar-extra" to="/player/discover" aria-current={location.pathname === "/player/discover" && !location.search.includes("view=libraries") ? "page" : undefined}><BrowseIcon name="search" />Search</Link>
        <SidebarLink to={PLAYER_HOME_ROUTE} label="Home" exact />
        {types.movies > 0 ? <SidebarLink to="/player/browse/movies" label="Movies" /> : null}
        {types.shows > 0 ? <SidebarLink to="/player/browse/shows" label="Shows" /> : null}
        {types.anime > 0 ? <SidebarLink to="/player/browse/anime" label="Anime" /> : null}
        {showLibraryLink ? <Link className="nav-link sidebar-extra" to="/player/discover?view=libraries" aria-current={onLibraries ? "page" : undefined}><BrowseIcon name="library" />Library</Link> : null}
        <SidebarLink to="/player/music" label="Music" />
        <SidebarLink to="/player/games" label="Games" />
        {showCollectionsLink ? <SidebarLink to="/player/collections" label="Collections" /> : null}
        <SidebarLink to="/player/my-list" label="My List" />
        <Link className="nav-link sidebar-extra" to="/player/settings" aria-current={location.pathname === "/player/settings" ? "page" : undefined}><BrowseIcon name="settings" />Settings</Link>
        <LiveTvNavigation runtime={runtime} enabled={liveTvEnabled} />
        {adminRoute ? (
          <a className="nav-link" href={adminRoute}>
            <span className="sidebar-symbol"><BrowseIcon name="server" /></span>Server
          </a>
        ) : null}
      </nav>
      {error ? <div className="browse-navigation-error" role="status">{error} <button className="text-button" onClick={() => setRetry(value => value + 1)}>Try again</button></div> : null}
      <form className="browse-mini-search" role="search" onSubmit={(event) => {
        event.preventDefault();
        const query = new FormData(event.currentTarget).get("q")?.toString().trim() ?? "";
        navigate(query ? `/player/discover?q=${encodeURIComponent(query)}` : "/player/discover");
      }}>
        <BrowseIcon name="search" />
        <input key={location.pathname === "/player/discover" ? "discover" : "elsewhere"} type="search" name="q" aria-label="Quick search"
          placeholder="Search" enterKeyHint="search" autoComplete="off"
          defaultValue={location.pathname === "/player/discover" ? new URLSearchParams(location.search).get("q") ?? "" : ""} />
      </form>
      <Link className="browse-search-link" to="/player/discover" aria-label="Search library"><BrowseIcon name="search" /></Link>
      <details ref={profileRef} className="browse-profile" onKeyDown={event => {
        if ((event.key === "Escape" || isTelevision(navigator.userAgent) && isTelevisionBackKey(event)) && event.currentTarget.open) { event.preventDefault(); event.stopPropagation(); event.currentTarget.open = false; event.currentTarget.querySelector("summary")?.focus(); }
      }}><summary aria-label="Account menu"><span className="browse-profile-avatar">{(auth.viewer?.profile.display_name ?? "V").slice(0, 1)}</span><span className="sidebar-profile-name">{auth.viewer?.profile.display_name ?? "Account"}</span></summary>
        <div><strong>{auth.viewer?.profile.display_name}</strong>
        {auth.viewer ? <small className="browse-profile-username">@{auth.viewer.profile.username}</small> : null}
        {phone && <div className="compact-browse-links" aria-label="Browse">
          {types.movies > 0 && <Link to="/player/browse/movies">Movies</Link>}
          {types.shows > 0 && <Link to="/player/browse/shows">Shows</Link>}
          {types.anime > 0 && <Link to="/player/browse/anime">Anime</Link>}
          <Link to="/player/music">Music</Link>
          <Link to="/player/games">Games</Link>
          {showCollectionsLink && <Link to="/player/collections">Collections</Link>}
          {adminRoute && <a href={adminRoute}>Server</a>}
        </div>}
        <Link to="/player/settings">Account & playback settings</Link>
        <button
          className="secondary-button"
          onClick={() => {
            // Keep this account signed in; the selector can come straight back.
            navigate(PLAYER_SIGN_IN_ROUTE, {
              state: { switchAccount: true, from: `${location.pathname}${location.search}` },
            });
          }}
        >
          Switch account
        </button>
        <button
        className="secondary-button"
        onClick={async () => {
          const active = readActiveAccount();
          await runtime.signOutBrowser(auth.session?.id ?? null);
          if (active && active.userId === auth.viewer?.profile.id) {
            await runtime.signOutSavedAccount?.(active.serverId, active.userId).catch(() => false);
            writeActiveAccount(null);
          }
          navigate(PLAYER_SIGN_IN_ROUTE, { replace: true });
        }}
      >
        Sign out
      </button></div></details>
    </aside>
  );
}

function SidebarLink({
  to,
  label,
  exact = false,
}: {
  to: string;
  label: string;
  exact?: boolean;
}) {
  const location = useLocation();
  const current = exact
    ? location.pathname === to || location.pathname === `${to}/`
    : location.pathname === to || location.pathname.startsWith(`${to}/`);
  return (
    <Link className={`nav-link ${current ? "current" : ""}`} to={to} aria-current={current ? "page" : undefined}>
      <span className="sidebar-symbol"><BrowseIcon name={label === "Home" ? "home" : label === "My List" ? "heart" : label === "Movies" ? "movies" : label === "Shows" ? "shows" : label === "Anime" ? "anime" : label === "Music" ? "music" : label === "Games" ? "games" : "collections"} /></span>{label}
    </Link>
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
      title="Home"
      description="Your next great watch starts here."
    >
      {error ? <div className="error-card">{error}</div> : null}
      {!home ? (
        !error ? <BrowseSkeleton label="Loading your library" hero /> : null
      ) : (
        <div className="detail-stack home-layout">
          {television && <TelevisionHomeClock />}
          <div className="tablet-home-heading"><h2>{homeGreeting(auth.viewer?.profile.display_name)}</h2></div>
          <HomeFeature home={home} runtime={runtime} onPlay={play}
            canManageLibrary={!isTelevision(navigator.userAgent) && (auth.viewer?.profile.role === "admin" || auth.access.global.includes("library_admin"))} />
          {(home.continueWatching.length > 0 || television && home.nextUp.length > 0) &&
            <div className="home-continue"><BrowseShelf title={television ? "Up next for you" : "Continue Watching"}
              expanded={showAllWatching && !television}
              action={!television && home.continueWatching.length > 4 &&
                <button className="home-shelf-toggle" aria-expanded={showAllWatching}
                  onClick={() => setShowAllWatching(value => !value)}>{showAllWatching ? "Show less" : "View all"}</button>}>
              {home.continueWatching.map(entry => <ContinueWatchingCard key={entry.playableRef} entry={entry} />)}
              {television && home.nextUp.filter(next => !home.continueWatching.some(entry => entry.playableRef === next.playableRef))
                .map(entry => <ContinueWatchingCard key={entry.playableRef} entry={entry} />)}
            </BrowseShelf></div>}
          {television && <div className="tv-home-hints" aria-hidden="true"><span><kbd>OK</kbd> Play</span><span><kbd>Hold OK</kbd> Details</span><span><kbd>◀ ▶ ▲ ▼</kbd> Move</span></div>}

          {home.recentRails.filter(rail => rail.items.length > 0).map(({ library, items }) =>
            <section className="browse-shelf recent-grid" key={library.id} aria-label={`Recently added to ${library.name}`}>
              <div className="shelf-heading"><h3>Recently added · {library.name}</h3><Link to={playerLibraryRoute(library.slug)}>View library</Link></div>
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

function TelevisionHomeClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 30000);
    return () => window.clearInterval(timer);
  }, []);
  return <time className="tv-home-clock" dateTime={now.toISOString()}>{now.toLocaleTimeString([], {hour: "2-digit", minute: "2-digit"})}</time>;
}

function homeGreeting(name?: string | null) {
  const hour = new Date().getHours();
  const greeting = hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening";
  return name ? `${greeting}, ${name}` : greeting;
}

function ContinueWatchingCard({ entry }: { entry: PlayerHome["continueWatching"][number] | PlayerNextUpEntry }) {
  const resumable = "resumable" in entry && entry.resumable;
  const position = "positionMs" in entry ? entry.positionMs : 0;
  const remaining = resumable && entry.runtimeMs && entry.runtimeMs > position
    ? `${formatRuntime(entry.runtimeMs - position)} left` : undefined;
  const episode = entry.playableTitle !== entry.title ? entry.playableTitle : undefined;
  return <article className="continue-card">
    <WatchLaunchLink className="continue-play" playableRef={entry.playableRef}
      startMode={resumable ? "resume" : "beginning"} ariaDescription={remaining}
      ariaLabel={`${resumable ? "Resume" : episodePlayLabel(entry.playableRef, {entry, fallback: "Play next episode:"})} ${entry.title}${episode ? ` — ${episode}` : ""}`}>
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
  </article>;
}

function HomeFeature({ home, runtime, onPlay, canManageLibrary }: { home: PlayerHome; runtime: VoltRuntimeLike; onPlay: (ref: string, resume: boolean) => void; canManageLibrary: boolean }) {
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
  useEffect(() => {
    if (isTelevision(navigator.userAgent) && document.activeElement === document.body) {
      playButton.current?.focus({preventScroll: true});
    }
  }, [feature?.titleSlug, detail?.playableRef]);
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
  if (!feature) return (
    <section className="home-feature">
      <div className="home-feature-copy">
        <h2>Your library is empty</h2>
        {canManageLibrary
          ? <a className="primary-button" href="/admin/library">Set up your library</a>
          : <p>Titles will appear here when your server has media available to you.</p>}
      </div>
    </section>
  );
  const matchingTitle = home.recentRails.filter((shelf) => shelf.library.slug === librarySlug).flatMap((shelf) => shelf.items)
    .find((title) => title.titleSlug === feature.titleSlug);
  const selection = matchingTitle ?? (detail ? { ...detail, runtimeMs: null } : null);
  const playable = resume?.playableRef ?? detail?.playableRef ?? detail?.nextUpEntry?.playableRef ?? recent?.playableRef;
  async function save() {
    if (!detail) return;
    setSaving(true); setError(null);
    try { const result = await runtime.setUserItemFavorite(detail.titleRef, !favorite); setFavorite(result.setUserItemFavorite.isFavorite); }
    catch (reason) { setError(String(reason)); }
    finally { setSaving(false); }
  }
  return <>
    <section className="home-feature" aria-label="Featured title">
    <BrowseArtwork url={detail?.backdropUrl ?? feature.backdropUrl ?? feature.posterUrl} title={feature.title} eager />
    <div className="home-feature-copy">
      <span className="eyebrow">{resume ? "Pick up where you left off" : "New to your library"}</span>
      <h2><TitleIdentity title={feature.title} logoUrl={detail?.metadata?.logoUrl} /></h2>
      <TitleFacts detail={detail} fallback={{ subtitle: feature.subtitle, runtimeMs: detail?.runtimeMs ?? null }} />
      <p>{detail?.summary ?? matchingTitle?.summary}</p>
      {resume?.resumable && !!resume.runtimeMs && <div className="hero-charge">
        <PlaybackProgressMeter positionMs={resume.positionMs} runtimeMs={resume.runtimeMs} />
        <span className="tech-value elapsed">{formatRuntime(resume.positionMs)} of {formatRuntime(resume.runtimeMs)}</span>
        <span className="tech-value remaining">{formatRuntime(Math.max(0, resume.runtimeMs - resume.positionMs))} left</span>
      </div>}
      <div className="preview-actions">
        {playable ? <button ref={playButton} className="primary-button" onClick={() => onPlay(playable, !!resume?.resumable)}>▶ {resume?.resumable ? "Resume" : episodePlayLabel(playable, {entry: resume, title: detail ?? matchingTitle})}</button> : null}
        {resume?.resumable && playable && <button className="secondary-button" onClick={() => onPlay(playable, false)}>Start over</button>}
        {detail && !resume?.resumable ? <TrailerButton runtime={runtime} titleRef={detail.titleRef} title={detail.title} hero /> : null}
        <button className="secondary-button" disabled={!detail || saving} aria-pressed={favorite} onClick={() => void save()}>{favorite ? "✓" : "+"} My List</button>
        {selection ? <button ref={trigger} className="hero-info" title="More info" aria-label="More info" onClick={() => setPreview({ item: selection, librarySlug })}><span aria-hidden="true">i</span><span className="tv-info-label">More info</span></button> : <Link className="secondary-button" to={playerTitleRoute(librarySlug, feature.titleSlug)}>More info</Link>}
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
    const limit = Math.max(LIBRARY_BATCH, loaded.current);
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

  return (
    <section className="library-catalog-page" ref={scope}>
      <header className="library-heading"><h1>{page?.library.name ?? "Library"}</h1>
        {page && <span>{page.totalCount} {page.totalCount === 1 ? "title" : "titles"}</span>}</header>
      {error ? <div className="error-card">{error}</div> : null}
      {loading ? (
        <BrowseSkeleton label="Loading titles" />
      ) : !page ? (
        <EmptyCatalogState
          title="Library not found"
          body="That library either does not exist or isn’t visible to the current viewer."
        />
      ) : (
        <>
        <YouTubeShelf videos={page.externalVideos ?? []} />
        <section aria-label="Browse library titles">
          {page.items.length > 0 ? (
            <LibraryBrowser key={page.library.slug} page={page} runtime={runtime} onFiltering={setFiltering}
              onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: watchLaunchState(resume ? "resume" : "beginning") })} />
          ) : (page.externalVideos?.length ?? 0) > 0 ? null : (
            <EmptyCatalogState
              title="No titles here yet"
              body="Once this library has browseable titles, they’ll show up here."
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
  return <div className="full-title-page">
    <Link className="back-link" aria-label="Back to library" to={playerLibraryRoute(librarySlug)}><span aria-hidden="true">←</span><span className="back-link-label">Back to library</span></Link>
    {error ? <div className="error-card" role="alert">{error}</div> : null}
    {loading ? <BrowseSkeleton label="Loading title" hero rows={1} /> : title ?
      <TitlePreview key={title.titleRef} initialDetail={title} fullPage
        selected={{ librarySlug, item: { ...title, runtimeMs: catalogue.find((entry) => entry.item.titleRef === title.titleRef)?.item.runtimeMs ?? null } }} catalogue={catalogue} runtime={runtime}
        onClose={() => navigate(playerLibraryRoute(librarySlug))}
        onSelect={(entry) => navigate(playerTitleRoute(entry.librarySlug, entry.item.titleSlug))}
        onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: watchLaunchState(resume ? "resume" : "beginning") })}
        playActions={title.kind === "MOVIE" ? <TitleActionRow bookmark={title.bookmark} playableRef={title.playableRef} /> :
          title.nextUpEntry || title.resumeEntry ? <div className="inline-form">
            {title.nextUpEntry ? <WatchLaunchLink className="primary-button" playableRef={title.nextUpEntry.playableRef} startMode="beginning">{episodePlayLabel(title.nextUpEntry.playableRef, {title, fallback: "Play next"})}</WatchLaunchLink> : null}
            {title.resumeEntry ? <WatchLaunchLink className={title.nextUpEntry ? "secondary-button" : "primary-button"} playableRef={title.resumeEntry.playableRef} startMode="resume">Resume</WatchLaunchLink> : null}
          </div> : undefined} /> : !error ? <EmptyCatalogState title="Title not found" body="This title is no longer available in your library." /> : null}
  </div>;
}

function PlayerSeasonPage({ runtime }: { runtime: VoltRuntimeLike }) {
  const catalogueRevision = useCatalogueRevision(runtime);
  const { librarySlug = "", titleSlug = "", seasonSlug = "" } = useParams();
  const [season, setSeason] = useState<PlayerSeasonDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    runtime.setPlayerShellIdle();
    setSeason(null); setLoading(true); setError(null);
    void runtime.loadPlayerSeason(librarySlug, titleSlug, seasonSlug).then((data) => {
      if (active) setSeason((data as { playerSeason?: PlayerSeasonDetail }).playerSeason ?? null);
    }).catch((reason) => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [librarySlug, runtime, seasonSlug, titleSlug, catalogueRevision]);

  return <PageSection title={season?.seasonTitle ?? "Season"} description={season?.title ?? "Choose your next episode."}>
    <Link className="back-link" to={playerTitleRoute(librarySlug, titleSlug)}>← Back to title</Link>
    {error ? <div className="error-card" role="alert">{error}</div> : null}
    {!season ? loading ? <BrowseSkeleton label="Loading episodes" rows={1} /> : !error ? <p>This season is no longer available.</p> : null : <div className="detail-stack season-page">
      <section className="season-hero">
        <BrowseArtwork url={season.backdropUrl ?? season.posterUrl} title={season.title} eager />
        <div className="season-copy"><span className="eyebrow">{season.episodes.length} episodes</span>
          <h2>{season.title}</h2><p>{season.summary ?? "Settle in and choose an episode."}</p>
          <div className="preview-actions">
            {season.resumeEntry ? <WatchLaunchLink className="primary-button" playableRef={season.resumeEntry.playableRef} startMode="resume">Resume {season.resumeEntry.playableTitle}</WatchLaunchLink> : null}
            {season.nextUpEntry ? <WatchLaunchLink className={season.resumeEntry ? "secondary-button" : "primary-button"} playableRef={season.nextUpEntry.playableRef} startMode="beginning">{episodePlayLabel(season.nextUpEntry.playableRef, {entry: season.nextUpEntry, season, fallback: "Play next"})}</WatchLaunchLink> :
              !season.resumeEntry && season.episodes[0] ? <WatchLaunchLink className="primary-button" playableRef={season.episodes[0].playableRef} startMode="beginning">{numberedPlayLabel(season.seasonNumber, season.episodes[0].episodeNumber)}</WatchLaunchLink> : null}
          </div>
        </div>
      </section>
      <Panel title="Episodes">
        {season.episodes.length ? <div className="episode-grid">{season.episodes.map((episode) =>
          <article className={`episode-card ${season.nextUpEntry?.playableRef === episode.playableRef ? "episode-card-next-up" : ""}`} key={episode.episodeId}>
            <WatchLaunchLink className="episode-art" playableRef={episode.playableRef} startMode={episode.bookmark?.resumable ? "resume" : "beginning"}>
              <BrowseArtwork url={episode.imageUrl} title={episode.title} /><span className="episode-play" aria-label={`${numberedPlayLabel(season.seasonNumber, episode.episodeNumber)} — ${episode.title}`}>▶</span>
            </WatchLaunchLink>
            <div className="episode-copy"><div className="episode-title"><strong><span>{episode.episodeNumber}. </span><span>{episode.title}</span></strong><small>{episode.runtimeMs ? formatRuntime(episode.runtimeMs) : ""}</small></div>
              {season.nextUpEntry?.playableRef === episode.playableRef ? <span className="eyebrow">Next up</span> : null}
              {episode.summary ? <p>{episode.summary}</p> : null}
              {episode.bookmark ? <PlaybackProgressMeter positionMs={episode.bookmark.positionMs} runtimeMs={episode.runtimeMs} /> : null}
              <div className="card-actions">
                {episode.bookmark?.resumable ? <WatchLaunchLink className="primary-button" playableRef={episode.playableRef} startMode="resume">Resume</WatchLaunchLink> : null}
                <WatchLaunchLink className="secondary-button" playableRef={episode.playableRef} startMode="beginning">{episode.bookmark?.resumable ? `${numberedPlayLabel(season.seasonNumber, episode.episodeNumber)} from beginning` : numberedPlayLabel(season.seasonNumber, episode.episodeNumber)}</WatchLaunchLink>
              </div>
            </div>
          </article>)}</div> : <EmptyCatalogState title="No episodes available" body="Episodes will appear after this season has been added to your library." />}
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
    return <div className="status-pill">No playable source is currently available.</div>;
  }
  return (
    <div className="inline-form">
      {bookmark?.resumable ? (
        <WatchLaunchLink
          className="primary-button"
          playableRef={playableRef}
          startMode="resume"
        >
          Resume at {formatRuntime(bookmark.positionMs)}
        </WatchLaunchLink>
      ) : (
        <WatchLaunchLink
          className="primary-button"
          playableRef={playableRef}
          startMode="beginning"
        >
          Play
        </WatchLaunchLink>
      )}
      {bookmark?.resumable ? <WatchLaunchLink
        className="secondary-button"
        playableRef={playableRef}
        startMode="beginning"
      >
        Play from beginning
      </WatchLaunchLink> : null}
    </div>
  );
}

function NextUpCard({ entry }: { entry: PlayerNextUpEntry }) {
  return (
    <article className="catalog-card next-up-card">
      <BrowseArtwork url={entry.backdropUrl ?? entry.posterUrl} title={entry.title} />
      <span className="catalog-kicker">next up</span>
      <strong>{entry.playableTitle}</strong>
      <p>{entry.title}</p>
      <p>{entry.subtitle ?? "Ready to play"}</p>
      {entry.runtimeMs ? <p className="tech-value">{formatRuntime(entry.runtimeMs)}</p> : null}
      <div className="card-actions">
        <WatchLaunchLink
          className="primary-button"
          playableRef={entry.playableRef}
          startMode="beginning"
        >
          {episodePlayLabel(entry.playableRef, {entry, fallback: "Play next"})}
        </WatchLaunchLink>
        <Link
          className="secondary-button"
          to={
            entry.seasonSlug
              ? playerSeasonRoute(entry.librarySlug, entry.titleSlug, entry.seasonSlug)
              : playerTitleRoute(entry.librarySlug, entry.titleSlug)
          }
        >
          Details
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
}: {
  children: ReactNode;
  className: string;
  ariaLabel?: string;
  ariaDescription?: string;
  playableRef: string;
  startMode: "resume" | "beginning";
}) {
  return (
    <Link
      className={className}
      aria-label={ariaLabel}
      aria-description={ariaDescription}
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
  const pendingWatchLoadKeyRef = useRef<string | null>(null);
  const activeWatchLoadKey = `${playableRef}:${requestedStartMode}`;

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
    setLoadError(null);
  }, [playableRef, requestedStartMode]);

  useEffect(() => {
    if (!playableRef || watchLaunchBlocked()) {
      return;
    }
    if (pendingWatchLoadKeyRef.current === activeWatchLoadKey) {
      return;
    }
    if (controller.playable?.playableRef === playableRef && controller.phase !== "idle") {
      return;
    }
    let cancelled = false;
    pendingWatchLoadKeyRef.current = activeWatchLoadKey;
    void runtime
      .loadWatch(playableRef, requestedStartMode, initialQuality(runtime.authSnapshot().viewer?.profile.id))
      .then(() => {
        if (!cancelled) {
          setLoadError(null);
        }
      })
      .catch((caught) => {
        if (!cancelled) {
          setLoadError(String(caught));
        }
      })
      .finally(() => {
        if (pendingWatchLoadKeyRef.current === activeWatchLoadKey) {
          pendingWatchLoadKeyRef.current = null;
        }
      });
    return () => {
      cancelled = true;
    };
  }, [
    activeWatchLoadKey,
    controller.playable?.playableRef,
    controller.phase,
    playableRef,
    requestedStartMode,
    runtime,
  ]);

  useEffect(() => {
    return () => {
      void runtime.stopPlayback().catch(() => undefined);
    };
  }, [runtime, playableRef]);

  // "Play from the beginning" applies once. After playback starts, a reload or a
  // return through history should resume where the viewer got to instead.
  useEffect(() => {
    if (controller.phase !== "playing" || launchState?.startMode !== "beginning") return;
    const entry = window.history.state as { usr?: WatchLaunchState } | null;
    if (entry?.usr?.startMode === "beginning") {
      window.history.replaceState({ ...entry, usr: { ...entry.usr, startMode: "resume" } }, "");
    }
  }, [controller.phase, launchState?.startMode]);

  const playable = controller.playable;
  const backHref =
    playable?.seasonSlug
      ? playerSeasonRoute(playable.library.slug, playable.titleSlug, playable.seasonSlug)
      : playable
        ? playerTitleRoute(playable.library.slug, playable.titleSlug)
        : PLAYER_HOME_ROUTE;

  if (!playable) {
    return (
      <div className="watch-shell">
        {loadError ? <div className="error-card watch-error">{loadError}</div> : null}
        <FullPageMessage
          title="Ready in a moment"
          body="Preparing your film or episode…"
        />
      </div>
    );
  }

  return (
    <div className="watch-shell">
      <ModernWatchPlaybackSurface
        backHref={backHref}
        controller={controller}
        loadError={loadError}
        onExit={() => {
          if ((window.history.state?.idx ?? 0) > 0) navigate(-1);
          else navigate(backHref, { replace: true });
        }}
        onRetry={(quality) => {
          setLoadError(null);
          void runtime.stopPlayback().catch(() => undefined)
            .then(() => runtime.loadWatch(playable.playableRef, "resume", quality ?? initialQuality(runtime.authSnapshot().viewer?.profile.id)))
            .catch((caught) => setLoadError(String(caught)));
        }}
        onPlayNext={(nextPlayableRef) =>
          navigate(playerWatchRoute(nextPlayableRef), {
            replace: true,
            state: watchLaunchState("beginning"),
          })
        }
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
  onExit,
  onPlayNext,
  onRetry,
  playable,
  runtime,
}: {
  backHref: string;
  controller: PlaybackControllerSnapshot;
  loadError: string | null;
  onExit: () => void;
  onPlayNext: (playableRef: string) => void;
  onRetry: (quality?: string) => void;
  playable: PlayerPlayable;
  runtime: VoltRuntimeLike;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [tvControls, setTvControls] = useState(() => isTelevision(navigator.userAgent));
  const [showDebug, setShowDebug] = useState(false);
  const [tracksOpen, setTracksOpen] = useState(false);
  const tracksButtonRef = useRef<HTMLButtonElement>(null);
  const settingsRef = useRef<HTMLDetailsElement>(null);
  const playButtonRef = useRef<HTMLButtonElement>(null);
  const railRef = useRef<HTMLDivElement>(null);
  const [qualityPending, setQualityPending] = useState(false);
  const [qualityError, setQualityError] = useState<string | null>(null);
  const controlsHoveredRef = useRef(false);
  const controlsFocusedRef = useRef(false);
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [surfaceError, setSurfaceError] = useState<string | null>(null);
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
        track.status === "READY" &&
        !track.requiresTranscode &&
        !!track.deliveryUrl,
    ) ?? null;
  const displayedTimelinePositionMs =
    controller.scrubPreviewPositionMs ?? controller.logicalPositionMs;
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
  const centerControlsVisible =
    controller.chromeVisible ||
    controller.paused ||
    controller.phase === "starting" ||
    controller.phase === "seeking" ||
    controller.phase === "recovering" ||
    controller.phase === "failed";
  const terminalErrorMessage =
    loadError ?? (controller.error?.recoverable ? null : controller.error?.message ?? null);
  const nextUpEntry = controller.nextUpEntry;
  const mediaSegments = useMediaSegments(playable.itemId, runtime.authSnapshot().access_token);
  const nextUpCountdownSeconds =
    controller.nextUpCountdownMs !== null ? Math.max(1, Math.ceil(controller.nextUpCountdownMs / 1000)) : null;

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
      controller.chromePinned || settingsOpen || tracksOpen || controlsHoveredRef.current || controlsFocusedRef.current ||
      controller.phase === "failed" ||
      controller.phase === "stopped"
    ) {
      return;
    }
    chromeHideTimerRef.current = window.setTimeout(() => {
      void runtime.hideChrome();
    }, tvControls ? TELEVISION_CHROME_HIDE_MS : 2400);
  });

  const showChrome = useEffectEvent(() => {
    runtime.showChrome();
    scheduleChromeHide();
  });

  const noteControlInteraction = useEffectEvent(() => {
    runtime.showChrome();
    scheduleChromeHide();
  });

  usePlaybackProgressSaver(runtime, controller);

  const { requestPlaybackStart, videoBindings, videoRef } = useWatchMediaBridge({
    controller,
    onPlaybackActivity: noteControlInteraction,
    runtime,
  });
  const [videoElement, setVideoElement] = useState<HTMLVideoElement | null>(null);
  useEffect(() => { setVideoElement(videoRef.current); });
  const seekForGroup = useCallback((positionMs: number) => runtime.seekTo(positionMs), [runtime]);
  useSyncPlayFollower({ itemId: playable.itemId, video: videoElement, seekTo: seekForGroup });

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
    if (controller.chromeVisible) return;
    if (lastPointer === null) { showChrome(); return; }
    if (Math.hypot(nextPointer.x - lastPointer.x, nextPointer.y - lastPointer.y) < 4) {
      return;
    }
    showChrome();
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
    const snapshot = (await runtime.playNextPlayable()) as PlaybackControllerSnapshot;
    const nextPlayableRef = snapshot.playable?.playableRef ?? null;
    if (nextPlayableRef) {
      onPlayNext(nextPlayableRef);
    }
  });

  useEffect(() => {
    scheduleChromeHide();
    return () => clearChromeHideTimer();
  }, [
    controller.chromePinned,
    controller.chromeVisible,
    controller.paused,
    controller.phase,
    playback?.session.id,
  ]);

  useEffect(() => {
    const handleShortcut = (event: KeyboardEvent) => {
      if (tvControls || !playback || shouldIgnorePlaybackShortcut(event)) {
        return;
      }
      noteControlInteraction();
      const key = event.key;
      if (key === " " || key.toLowerCase() === "k") {
        event.preventDefault();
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
        void runtime.setPlaybackRate(stepPlaybackRate(controller.playbackRate, -1));
        return;
      }
      if (key === ">" || (event.shiftKey && key === ".")) {
        event.preventDefault();
        void runtime.setPlaybackRate(stepPlaybackRate(controller.playbackRate, 1));
      }
    };
    window.addEventListener("keydown", handleShortcut);
    return () => window.removeEventListener("keydown", handleShortcut);
  }, [
    controller.playbackRate,
    currentChapterIndex,
    playback,
    playable.chapters.length,
    runtime,
    timelineMaxMs,
    tvControls,
  ]);

  const closeTracks = () => {
    setTracksOpen(false);
    runtime.setChromePinned(false);
    tracksButtonRef.current?.focus({ preventScroll: true });
    scheduleChromeHide();
  };
  const closeSettings = () => {
    if (settingsRef.current) settingsRef.current.open = false;
    setSettingsOpen(false);
    runtime.setChromePinned(false);
    settingsRef.current?.querySelector("summary")?.focus({ preventScroll: true });
  };
  const { seek: televisionSeek } = useTelevisionPlaybackKeys({
    enabled: tvControls,
    stageRef,
    playButtonRef,
    railRef,
    controller,
    runtime,
    timelineMaxMs,
    tracksOpen,
    closeTracks,
    settingsOpen,
    closeSettings,
    togglePlayback: () => togglePlayback(),
    noteInteraction: () => noteControlInteraction(),
    onExit,
  });

  // Hidden controls must not keep an invisible focus ring.
  useEffect(() => {
    if (!tvControls || controller.chromeVisible || controller.paused || tracksOpen || settingsOpen) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement && active !== stageRef.current && active.closest(".watch-osd")) {
      stageRef.current?.focus({ preventScroll: true });
    }
  }, [tvControls, controller.chromeVisible, controller.paused, tracksOpen, settingsOpen]);

  useEffect(() => {
    if (tvControls && document.activeElement === document.body) stageRef.current?.focus({ preventScroll: true });
  }, [tvControls]);

  const introChapter = introChapterAt(playable.chapters ?? [], controller.logicalPositionMs);
  const televisionBuffering = tvControls && !controller.paused && !terminalErrorMessage
    && (controller.phase === "starting" || controller.phase === "seeking" || controller.phase === "recovering");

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
    void playNextFromController();
  }, [
    controller.autoplayNextCanceled,
    controller.autoplayNextEnabled,
    controller.nextUpCountdownMs,
    controller.nextUpEntry,
    controller.nextUpVisible,
    controller.playable?.playableRef,
    playNextFromController,
  ]);

  const settingsMenu = (
          <details ref={settingsRef} className="watch-settings" open={settingsOpen} onToggle={event => {
            const open = event.currentTarget.open; setSettingsOpen(open); runtime.setChromePinned(open || controlsHoveredRef.current || controlsFocusedRef.current);
            if (!open) scheduleChromeHide();
            // A remote has no pointer: move focus into the menu it just opened.
            else if (tvControls) { const menu = event.currentTarget; window.requestAnimationFrame(() => menu.querySelector<HTMLElement>(".watch-controls-inline select:not([disabled]), .watch-controls-inline button")?.focus({ preventScroll: true })); }
          }}>
            <summary aria-label="Playback settings" title="Playback settings"><PlayerIcon name="settings" /></summary>
            <div className="watch-controls-inline">
              <label className="watch-inline-select"><span>Quality</span>
                <select aria-label="Playback quality" value={controller.qualityPreference ?? "auto"} disabled={!playback || qualityPending}
                  onChange={event => {
                    const quality = event.currentTarget.value;
                    setQualityPending(true); setQualityError(null); noteControlInteraction();
                    void runtime.setPlaybackQuality(quality).catch(error => setQualityError(String(error)))
                      .finally(() => setQualityPending(false));
                  }}>
                  <option value="auto">Auto · original quality</option>
                  <option value="direct">Direct play</option>
                  <option value="2160">Up to 4K · 40 Mbps</option>
                  <option value="1080">Up to 1080p · 10 Mbps</option>
                  <option value="720">Up to 720p · 4 Mbps</option>
                  <option value="480">Up to 480p · 1.5 Mbps</option>
                </select>
              </label>
              <p className="watch-settings-note">{qualityPending ? "Changing quality…" : "Quality limits preserve the original size when the source is smaller. Direct play requires compatible media and tracks."}</p>
              {qualityError ? <p className="watch-settings-error" role="alert">{qualityError}</p> : null}

              {(trackOptions?.audioTracks?.length ?? 0) > 0 ? (
                <ModernWatchSelect
                  ariaLabel="Audio track"
                  label="Audio"
                  onBlur={() => {
                    runtime.setChromePinned(settingsOpen || controlsHoveredRef.current || controlsFocusedRef.current);
                    scheduleChromeHide();
                  }}
                  onChange={(event) => {
                    noteControlInteraction();
                    void runtime.setAudioTrack(parseOptionalTrackIndex(event.currentTarget.value));
                  }}
                  onFocus={() => {
                    runtime.setChromePinned(true);
                    noteControlInteraction();
                  }}
                  value={controller.selectedAudioTrackIndex?.toString() ?? ""}
                >
                  <option value="">Auto</option>
                  {trackOptions?.audioTracks?.map((track) => (
                    <option key={track.streamIndex} value={track.streamIndex}>
                      {audioTrackLabel(track)}
                    </option>
                  ))}
                </ModernWatchSelect>
              ) : null}
              {(trackOptions?.subtitleTracks?.length ?? 0) > 0 ? (
                <ModernWatchSelect
                  ariaLabel="Subtitle track"
                  label="Subtitles"
                  onBlur={() => {
                    runtime.setChromePinned(settingsOpen || controlsHoveredRef.current || controlsFocusedRef.current);
                    scheduleChromeHide();
                  }}
                  onChange={(event) => {
                    noteControlInteraction();
                    void runtime.setSubtitleTrack(parseOptionalTrackIndex(event.currentTarget.value));
                  }}
                  onFocus={() => {
                    runtime.setChromePinned(true);
                    noteControlInteraction();
                  }}
                  value={controller.selectedSubtitleTrackIndex?.toString() ?? ""}
                >
                  <option value="">Off</option>
                  {trackOptions?.subtitleTracks?.map((track) => (
                    <option
                      disabled={track.status !== "READY" && !track.requiresTranscode}
                      key={track.streamIndex}
                      value={track.streamIndex}
                    >
                      {subtitleTrackOptionLabel(track)}
                    </option>
                  ))}
                </ModernWatchSelect>
              ) : null}
              <WatchTogetherPanel itemId={playable.itemId} positionMs={controller.logicalPositionMs} title={playable.title} />
              <RemoteSubtitleSearch
                itemId={playable.itemId}
                accessToken={runtime.authSnapshot().access_token}
                onAdded={async () => {
                  // Re-negotiating playback picks up the new subtitle track.
                  await runtime.setPlaybackQuality(controller.qualityPreference ?? "auto").catch(() => undefined);
                }}
              />
              {nextUpEntry ? (
                <button
                  className={`watch-control-button ${controller.autoplayNextEnabled ? "watch-control-button-primary" : ""}`}
                  onClick={() => {
                    noteControlInteraction();
                    void runtime.setAutoplayNextEnabled(!controller.autoplayNextEnabled);
                  }}
                  type="button"
                >
                  Autoplay {controller.autoplayNextEnabled ? "on" : "off"}
                </button>
              ) : null}
              <details className="watch-debug-options">
                <summary>Debug options</summary>
                <label><input type="checkbox" checked={showDebug} onChange={event => setShowDebug(event.currentTarget.checked)} /> Show playback statistics</label>
                <label><input type="checkbox" checked={tvControls} onChange={event => setTvControls(event.currentTarget.checked)} /> TV controls</label>
                {showDebug ? <dl className="watch-debug-stats" aria-label="Playback statistics">
                  <dt>Delivery</dt><dd>{playback?.session.selectedMethod ?? "Preparing"}</dd>
                  <dt>Resolution</dt><dd>{videoRef.current?.videoWidth ?? 0} × {videoRef.current?.videoHeight ?? 0}</dd>
                  <dt>State</dt><dd>{controller.phase}</dd>
                  <dt>Buffered</dt><dd>{Math.max(0, (bufferedUntilMs - controller.logicalPositionMs) / 1000).toFixed(1)} s</dd>
                  <dt>Player</dt><dd>{controller.attachStrategy ?? "Preparing"}</dd>
                  <dt>Dropped frames</dt><dd>{videoRef.current?.getVideoPlaybackQuality?.().droppedVideoFrames ?? 0}</dd>
                  <dt>Decision</dt><dd>{decision?.reasonCodes.join(", ") || "Compatible source"}</dd>
                </dl> : null}
              </details>
            </div>
          </details>
  );

  return (
    <div
      ref={stageRef}
      className={`watch-stage volt-cinema${tvControls ? " watch-tv" : ""}${!controller.chromeVisible ? " chrome-hidden" : ""}`}
      tabIndex={-1}
      aria-label={tvControls ? "Video. Press OK for controls." : undefined}
      onMouseMove={(event) => handleStagePointerMove(event)}
      onPointerDown={(event) => {
        lastStagePointerRef.current = {
          x: event.clientX,
          y: event.clientY,
        };
        showChrome();
      }}
    >
      <div className={`watch-osd watch-osd-top ${controller.chromeVisible ? "is-visible" : ""}`}>
        <div className="watch-osd-gradient" />
        <div className="watch-osd-content">
          <Link className="watch-back-button" to={backHref} aria-label="Back to browse" title="Back to browse">
            <PlayerIcon name="back" />
          </Link>
          <div className="watch-title-stack">
            <h1><PlayerTitleIdentity key={playable.titleRef} playable={playable} runtime={runtime} /></h1>
            {playable.itemKind === "EPISODE" ? <>
              <p className="watch-episode-name">{playable.displayTitle}</p>
              {episodeCoordinates(playable) ? <p className="watch-episode-coordinates">{episodeCoordinates(playable)}</p> : null}
            </> : null}
          </div>

        </div>
      </div>

      <div className="watch-video-stage">
        <video
          {...videoBindings}
          autoPlay={!controller.paused}
          playsInline
          className="direct-player watch-video"
          ref={videoRef}
          onVolumeChange={(event) => { setVolume(event.currentTarget.volume); setMuted(event.currentTarget.muted); }}
        >
          {activeSubtitleTrack?.deliveryUrl ? (
            <track
              default
              key={`${playback?.lease.id ?? "playback"}-${activeSubtitleTrack.streamIndex}`}
              kind="subtitles"
              label={subtitleTrackLabel(activeSubtitleTrack)}
              src={resolvePlaybackAssetUrl(activeSubtitleTrack.deliveryUrl)}
              srcLang={subtitleTrackLanguage(activeSubtitleTrack.language)}
            />
          ) : null}
        </video>
        <SkipSegmentButton
          segments={mediaSegments}
          positionMs={controller.logicalPositionMs}
          durationMs={controller.logicalRuntimeMs ?? null}
          hasNext={Boolean(nextUpEntry)}
          autoFocus={tvControls}
          onSeek={positionMs => { noteControlInteraction(); void runtime.seekTo(positionMs); }}
          onPlayNext={() => { noteControlInteraction(); void playNextFromController(); }}
        />
        <div className="watch-center-overlay">
          {tvControls && controller.nextUpVisible && nextUpEntry && !terminalErrorMessage ? (
            <TelevisionNextUp
              title={nextUpEntry.playableTitle}
              label={nextUpEntry.subtitle ?? nextUpEntry.title}
              autoplay={controller.autoplayNextEnabled && !controller.autoplayNextCanceled}
              countdownSeconds={nextUpCountdownSeconds}
              takeFocus={!televisionSeek && !tracksOpen && !settingsOpen && !controller.chromeVisible}
              onPlay={() => { noteControlInteraction(); void playNextFromController(); }}
              onWatchCredits={() => { runtime.dismissNextUpForCurrentPlayable(); stageRef.current?.focus({ preventScroll: true }); }}
            />
          ) : null}
          {!tvControls && controller.nextUpVisible && nextUpEntry ? (
            <div className="watch-next-up-overlay">
              <span className="catalog-kicker">Up next</span>
              <strong>{nextUpEntry.playableTitle}</strong>
              <p>{nextUpEntry.title}</p>
              <p>
                {controller.autoplayNextEnabled
                  ? controller.autoplayNextCanceled
                    ? "Autoplay canceled for this episode."
                    : nextUpCountdownSeconds !== null
                      ? `Playing next in ${nextUpCountdownSeconds}s`
                      : "Ready when you are."
                  : "Autoplay is off for this browser."}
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
                  {episodePlayLabel(nextUpEntry.playableRef, {entry: nextUpEntry, fallback: "Play next"})}
                </button>
                {controller.autoplayNextEnabled && !controller.autoplayNextCanceled && controller.nextUpCountdownMs !== null ? (
                  <button
                    className="secondary-button"
                    onClick={() => {
                      noteControlInteraction();
                      runtime.dismissNextUpForCurrentPlayable();
                    }}
                    type="button"
                  >
                    Cancel autoplay
                  </button>
                ) : null}
              </div>
            </div>
          ) : null}
          {centerControlsVisible ? (
            <div className="watch-center-transport">
              <button
                aria-label="Rewind 10 seconds"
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
              <button
                aria-label={
                  controller.playbackActionRequired
                    ? "Start stream"
                    : controller.paused
                      ? "Resume playback"
                      : "Pause playback"
                }
                className="watch-center-button watch-center-button-primary"
                onClick={() => {
                  togglePlayback();
                }}
                type="button"
              >
                {controller.paused || controller.playbackActionRequired ? <WatchPlayGlyph /> : <WatchPauseGlyph />}
              </button>
              <button
                aria-label="Forward 10 seconds"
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
            </div>
          ) : null}
          {controller.playbackActionRequired && !terminalErrorMessage ? (
            <button className="primary-button watch-start-prompt" type="button" onClick={() => togglePlayback()}>
              {tvControls ? "Press OK to play" : "Tap to play"}
            </button>
          ) : null}
          {televisionBuffering ? <TelevisionBuffering /> : null}
          {tvControls && terminalErrorMessage ? (
            <TelevisionPlaybackError
              message={terminalErrorMessage}
              positionMs={controller.logicalPositionMs}
              onRetry={() => onRetry()}
              onLowerQuality={() => onRetry("720")}
              onBack={onExit}
            />
          ) : terminalErrorMessage || surfaceError ? (
            <div className="error-card watch-center-error">{terminalErrorMessage ?? surfaceError}</div>
          ) : null}
        </div>
      </div>

      {tvControls && tracksOpen ? <>
        <TelevisionTracksPanel
          trackOptions={trackOptions}
          selectedAudio={controller.selectedAudioTrackIndex}
          selectedSubtitle={controller.selectedSubtitleTrackIndex}
          onAudio={(index) => { noteControlInteraction(); void runtime.setAudioTrack(index); }}
          onSubtitle={(index) => { noteControlInteraction(); void runtime.setSubtitleTrack(index); }}
          onMore={() => {
            setTracksOpen(false);
            setSettingsOpen(true);
            runtime.setChromePinned(true);
            window.requestAnimationFrame(() => settingsRef.current?.querySelector<HTMLElement>("select,button")?.focus({ preventScroll: true }));
          }}
          onClose={closeTracks}
        />
        <div className="tv-key-hints tv-tracks-hints" aria-hidden="true"><span><kbd>OK</kbd>Choose</span><span><kbd>▲ ▼</kbd>Move</span><span><kbd>Back</kbd>Close</span></div>
      </> : null}
      <div className={`watch-osd watch-osd-bottom ${controller.chromeVisible || controller.paused || controller.playbackActionRequired ? "is-visible" : ""}`}>
        <div className="watch-osd-gradient watch-osd-gradient-bottom" />
        <div className="watch-osd-content watch-osd-content-bottom"
          onMouseEnter={() => { controlsHoveredRef.current = true; clearChromeHideTimer(); runtime.setChromePinned(true); }}
          onMouseLeave={() => { controlsHoveredRef.current = false; runtime.setChromePinned(settingsOpen || controlsFocusedRef.current); scheduleChromeHide(); }}
          onFocusCapture={event => { if (!tvControls && event.target.matches(":focus-visible")) { controlsFocusedRef.current = true; runtime.setChromePinned(true); } }}
          onBlurCapture={event => { if (!event.currentTarget.contains(event.relatedTarget)) { controlsFocusedRef.current = false; runtime.setChromePinned(settingsOpen || controlsHoveredRef.current); scheduleChromeHide(); } }}
        >


          {tvControls ? <div className="tv-skip-row">
            {introChapter?.endPositionMs != null ? <button type="button" className="tv-skip-intro" tabIndex={-1}
              onClick={() => { noteControlInteraction(); void runtime.seekTo(introChapter.endPositionMs ?? 0); }}>Skip intro</button> : null}
          </div> : null}
          <div ref={railRef} className={tvControls ? "tv-timeline" : "watch-timeline"}>
          {tvControls && televisionSeek ? <TelevisionSeekPreview seek={televisionSeek} maxMs={timelineMaxMs} /> : null}
          <ModernWatchRail
            bufferedPercent={bufferPercent}
            chapters={playable.chapters}
            currentPositionMs={displayedTimelinePositionMs}
            maxPositionMs={timelineMaxMs}
            onCommit={(positionMs) => {
              noteControlInteraction();
              runtime.beginScrub(positionMs);
              runtime.updateScrub(positionMs);
              return runtime.commitScrub();
            }}
            progressPercent={progressPercent}
          />
          {tvControls && televisionSeek && timelineMaxMs > 0 ? <span className="tv-seek-target" aria-hidden="true" style={{
            left: `${Math.min(televisionSeek.originMs, televisionSeek.targetMs) / timelineMaxMs * 100}%`,
            width: `${Math.abs(televisionSeek.targetMs - televisionSeek.originMs) / timelineMaxMs * 100}%`,
          }} /> : null}
          {tvControls ? <div className="tv-timeline-times"><span>{televisionClock(televisionSeek?.originMs ?? controller.logicalPositionMs)}</span>
            <span>{remainingLabel(displayedTimelinePositionMs, timelineMaxMs)}</span></div> : null}
          </div>
          {tvControls && televisionSeek ? <TelevisionSeekHints /> : null}
          {tvControls && !televisionSeek ? <div className="tv-transport">
            <span aria-hidden="true" />
            <div className="tv-transport-centre">
              <button type="button" className="tv-round" aria-label="Back 10 seconds"
                onClick={() => { noteControlInteraction(); void runtime.seekRelative(-LONG_REWIND_MS); }}><WatchSeekGlyph direction="backward" /></button>
              <button ref={playButtonRef} type="button" className="tv-round tv-round-primary"
                aria-label={controller.playbackActionRequired ? "Start stream" : controller.paused ? "Play" : "Pause"}
                onClick={() => togglePlayback()}>{controller.paused || controller.playbackActionRequired ? <WatchPlayGlyph /> : <WatchPauseGlyph />}</button>
              <button type="button" className="tv-round" aria-label="Forward 10 seconds"
                onClick={() => { noteControlInteraction(); void runtime.seekRelative(SHORT_FORWARD_MS); }}><WatchSeekGlyph direction="forward" /></button>
            </div>
            <div className="tv-transport-side">
              <button ref={tracksButtonRef} type="button" className="tv-round" aria-label="Audio and subtitles" aria-expanded={tracksOpen}
                onClick={() => { noteControlInteraction(); runtime.setChromePinned(true); setTracksOpen(true); }}>
                <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2" /><path d="M7 13h4M13 13h4M7 16h7" /></svg>
              </button>
              {settingsMenu}
            </div>
          </div> : null}

          <div className="watch-transport-row">
            <div className="watch-volume">
              <button className="watch-icon-button" type="button" aria-label={muted || volume === 0 ? "Unmute" : "Mute"}
                title={muted || volume === 0 ? "Unmute" : "Mute"} onClick={() => {
                  if (videoRef.current) {
                    const silent = videoRef.current.muted || videoRef.current.volume === 0;
                    if (silent && videoRef.current.volume === 0) videoRef.current.volume = 1;
                    videoRef.current.muted = !silent;
                  }
                  noteControlInteraction();
                }}><PlayerIcon name={muted || volume === 0 ? "muted" : "volume"} /></button>
              <div className="watch-volume-popup">
                <input aria-label="Volume" type="range" min="0" max="1" step="0.05" value={muted ? 0 : volume} onChange={event => {
                  if (videoRef.current) { videoRef.current.volume = Number(event.currentTarget.value); videoRef.current.muted = false; }
                  noteControlInteraction();
                }} />
              </div>
            </div>
            <div className="watch-transport-time">
              <strong>{formatPlaybackClock(displayedTimelinePositionMs)}</strong>
              <span>/ {formatPlaybackClock(timelineMaxMs)}</span>
            </div>
            <div className="watch-action-cluster">
          {tvControls ? null : settingsMenu}
              <button className="watch-icon-button" type="button" aria-label={fullscreen ? "Exit fullscreen" : "Fullscreen"}
                title={fullscreen ? "Exit fullscreen" : "Fullscreen"} onClick={() => {
                  noteControlInteraction(); setSurfaceError(null);
                  void toggleVideoFullscreen(stageRef.current, videoRef.current)
                    .catch(() => setSurfaceError("Fullscreen isn't available yet. Start the video first, then try again."));
                }}><PlayerIcon name={fullscreen ? "restore" : "fullscreen"} /></button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function ModernWatchSelect({
  ariaLabel,
  children,
  label,
  onBlur,
  onChange,
  onFocus,
  value,
}: {
  ariaLabel: string;
  children: ReactNode;
  label: string;
  onBlur: () => void;
  onChange: (event: FormEvent<HTMLSelectElement>) => void;
  onFocus: () => void;
  value: string;
}) {
  return (
    <label className="watch-inline-select" onPointerDown={onFocus}>
      <span>{label}</span>
      <select
        aria-label={ariaLabel}
        onBlur={onBlur}
        onChange={(event) => {
          onChange(event);
          const select = event.currentTarget;
          queueMicrotask(() => {
            if (document.activeElement === select) {
              select.blur();
            }
          });
        }}
        onFocus={onFocus}
        value={value}
      >
        {children}
      </select>
    </label>
  );
}

export function ModernWatchRail({ bufferedPercent, chapters, currentPositionMs, maxPositionMs, onCommit, progressPercent }: {
  bufferedPercent: number; chapters: PlayerChapter[]; currentPositionMs: number; maxPositionMs: number;
  onCommit: (positionMs: number) => Promise<unknown>; progressPercent: number;
}) {
  const shellRef = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const draftRef = useRef<number | null>(null);
  const committing = useRef(false);
  const [draft, setDraft] = useState<number | null>(null);
  const [proximity, setProximity] = useState(0);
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
  return <div ref={shellRef} className="watch-rail-shell" style={{ "--watch-rail-proximity": proximity } as CSSProperties}
    onPointerEnter={() => setProximity(1)} onPointerLeave={() => { if (!dragging.current) setProximity(0); }}>
    <div className="watch-rail-track">
      <div className="watch-rail-buffer" style={{ width: `${bufferedPercent}%` }} />
      <div className="watch-rail-progress" style={{ width: `${percent}%` }} />
      {maxPositionMs > 0 ? chapters.map((chapter, index) => <span aria-hidden="true" className="watch-rail-marker"
        key={`${chapter.startPositionMs}-${index}`} style={{ left: `${Math.max(0,Math.min(100,chapter.startPositionMs/maxPositionMs*100))}%` }} />) : null}
      <div className="watch-rail-thumb" style={{ left: `${percent}%` }} />
    </div>
    <input aria-label="Playback timeline" className="watch-rail-input" type="range" min={0} max={Math.max(1,maxPositionMs)} step={1000}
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
      onKeyUp={event => { if (["ArrowLeft","ArrowRight","ArrowUp","ArrowDown","Home","End","PageUp","PageDown"].includes(event.key)) commit(); }} />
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
        <path d="M20 8a9 9 0 1 0 1 8M20 3v5h-5" />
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
    <div className="empty-state">
      <strong>{title}</strong>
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
  description: string;
  children: ReactNode;
}) {
  return (
    <section className="page-section">
      <div className="page-heading">
        <span className="eyebrow">Volt</span>
        <h1>{title}</h1>
        <p>{description}</p>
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
  return chapter.title?.trim() || `Chapter ${index + 1}`;
}

function shouldIgnorePlaybackShortcut(event: KeyboardEvent): boolean {
  if (event.altKey || event.ctrlKey || event.metaKey) {
    return true;
  }
  const target = event.target;
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName.toLowerCase();
  return (
    target.isContentEditable ||
    tag === "input" ||
    tag === "textarea" ||
    tag === "select" ||
    tag === "button"
  );
}

function formatPlaybackClock(positionMs: number): string {
  const totalSeconds = Math.max(0, Math.floor(positionMs / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${hours}:${minutes.toString().padStart(2, "0")}:${seconds
      .toString()
      .padStart(2, "0")}`;
  }
  return `${minutes}:${seconds.toString().padStart(2, "0")}`;
}

function parseOptionalTrackIndex(value: string): number | null {
  if (!value) {
    return null;
  }
  const parsed = Number.parseInt(value, 10);
  return Number.isNaN(parsed) ? null : parsed;
}

function FullPageMessage({ title, body }: { title: string; body: string }) {
  return (
    <div className="sign-in-page">
      <div className="auth-card">
        <span className="eyebrow">Volt</span>
        <h1>{title}</h1>
        <p>{body}</p>
      </div>
    </div>
  );
}


