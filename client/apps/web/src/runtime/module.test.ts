import { describe, expect, it, vi } from "vitest";

import type { RuntimeEvent, VoltRuntimeLike } from "./module";
import { normalizeFromWasm, renewExpiringSession, SESSION_RENEW_MARGIN_MS, wrapWasmRuntime } from "./module";

describe("browser session renewal", () => {
  const auth = (expiresInMs: number) => ({
    is_authenticated: true,
    access_token_expires_at_ms: Date.now() + expiresInMs,
    viewer: {profile: {id: "user-1"}},
  });

  it("renews an access token that is about to expire before the next request", async () => {
    const order: string[] = [];
    const runtime = wrapWasmRuntime({
      authSnapshot: () => auth(60_000),
      refreshBrowserSession: vi.fn(async (userId: string | null) => { order.push(`refresh:${userId}`); }),
      loadPlayerHome: vi.fn(async () => { order.push("home"); return {}; }),
    } as unknown as VoltRuntimeLike);
    await runtime.loadPlayerHome();
    expect(order).toEqual(["refresh:user-1", "home"]);
  });

  it("leaves a fresh token alone and ignores a failed renewal", async () => {
    const refresh = vi.fn().mockRejectedValue(new Error("offline"));
    const runtime = {refreshBrowserSession: refresh} as unknown as VoltRuntimeLike;
    await renewExpiringSession(runtime, auth(SESSION_RENEW_MARGIN_MS * 2) as never);
    expect(refresh).not.toHaveBeenCalled();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    await expect(renewExpiringSession(runtime, auth(1_000) as never)).resolves.toBeUndefined();
    expect(refresh).toHaveBeenCalledWith("user-1");
    warn.mockRestore();
  });
});

describe("runtime module wasm normalization", () => {
  it("asks again when the menu is still empty, and caches it once titles are counted", async () => {
    const load = vi.fn().mockResolvedValueOnce({discoveryNavigation: {movies: 0, shows: 0, anime: 0}})
      .mockResolvedValue({discoveryNavigation: {movies: 1, shows: 0, anime: 0}});
    const runtime = wrapWasmRuntime({loadDiscoveryNavigation: load} as unknown as VoltRuntimeLike);
    await runtime.loadDiscoveryNavigation();
    await expect(runtime.loadDiscoveryNavigation()).resolves.toEqual({discoveryNavigation: {movies: 1, shows: 0, anime: 0}});
    await runtime.loadDiscoveryNavigation();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("keeps browse results cached through maintenance events but refreshes changed libraries", async () => {
    let emit: (event: RuntimeEvent) => void = () => {};
    const load = vi.fn().mockResolvedValue({playerHome: {}});
    const runtime = wrapWasmRuntime({loadPlayerHome: load, subscribe: (listener: typeof emit) => { emit = listener; }} as unknown as VoltRuntimeLike);
    await runtime.loadPlayerHome();
    for (const changedScopes of [["jobs", "operations", "audit"], ["operations"], []]) {
      emit({kind: "data_invalidated", changedScopes} as RuntimeEvent);
      await runtime.loadPlayerHome();
    }
    expect(load).toHaveBeenCalledTimes(1);
    emit({kind: "data_invalidated", changedScopes: ["library"]} as RuntimeEvent);
    await runtime.loadPlayerHome();
    expect(load).toHaveBeenCalledTimes(2);
  });
  it("queues pointer and media callbacks behind an unfinished seek", async () => {
    let releaseSeek: () => void = () => { throw new Error("seek did not start"); };
    const order: string[] = [];
    const runtime = wrapWasmRuntime({
      seekTo: async () => {
        order.push("seek:start");
        await new Promise<void>((resolve) => { releaseSeek = resolve; });
        order.push("seek:end");
      },
      showChrome: () => { order.push("chrome"); },
      bridgeTimeUpdate: () => { order.push("time"); },
      stopPlayback: async () => { order.push("stop"); },
    } as unknown as VoltRuntimeLike);
    const seek = runtime.seekTo(65_000);
    await Promise.resolve();
    runtime.showChrome();
    runtime.bridgeTimeUpdate(65_000, 70_000);
    const stop = runtime.stopPlayback();
    expect(order).toEqual(["seek:start"]);
    releaseSeek();
    await Promise.all([seek, stop]);
    expect(order).toEqual(["seek:start", "seek:end", "chrome", "time", "stop"]);
  });

  it("allows route subscriptions and snapshots while Rust has a pending borrow", async () => {
    let borrowed = false;
    let release: () => void = () => {};
    let emit: (event: RuntimeEvent) => void = () => {};
    const checkBorrow = () => { if (borrowed) throw new Error("recursive Rust borrow"); };
    const dispose = vi.fn(checkBorrow);
    const underlyingSubscribe = vi.fn((listener: typeof emit) => {
      checkBorrow(); emit = listener; return 1;
    });
    const runtime = wrapWasmRuntime({
      subscribe: underlyingSubscribe,
      unsubscribe: checkBorrow,
      authSnapshot: () => { checkBorrow(); return { is_authenticated: false }; },
      loadPlayerHome: async () => {
        borrowed = true;
        await new Promise<void>((resolve) => { release = resolve; });
        borrowed = false;
        return { playerHome: {} };
      },
      dispose,
    } as unknown as VoltRuntimeLike);
    const oldListener = vi.fn();
    const oldId = runtime.subscribe(oldListener);
    const pending = runtime.loadPlayerHome();
    await Promise.resolve();
    runtime.unsubscribe(oldId);
    const newListener = vi.fn();
    runtime.subscribe(newListener);
    emit({ kind: "auth_changed", authSnapshot: { is_authenticated: true } } as RuntimeEvent);
    expect(runtime.authSnapshot().is_authenticated).toBe(true);
    expect(oldListener).not.toHaveBeenCalled();
    expect(newListener).toHaveBeenCalledTimes(1);
    expect(underlyingSubscribe).toHaveBeenCalledTimes(1);
    runtime.dispose();
    expect(dispose).not.toHaveBeenCalled();
    release();
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
    await Promise.resolve();
    await Promise.resolve();
    expect(dispose).toHaveBeenCalledTimes(1);
  });

  it("coalesces catalogue refreshes during ingest and permits a fresh read afterwards", async () => {
    let release: () => void = () => {};
    const load = vi.fn(async () => {
      await new Promise<void>((resolve) => { release = resolve; });
      return { playerHome: {} };
    });
    let emit: (event: RuntimeEvent) => void = () => {};
    const runtime = wrapWasmRuntime({ loadPlayerHome: load, subscribe: (listener: typeof emit) => { emit = listener; } } as unknown as VoltRuntimeLike);
    const first = runtime.loadPlayerHome();
    const duplicate = runtime.loadPlayerHome();
    expect(duplicate).toBe(first);
    await Promise.resolve();
    expect(load).toHaveBeenCalledTimes(1);
    release();
    await first;
    emit({ kind: "data_invalidated" } as RuntimeEvent);
    const fresh = runtime.loadPlayerHome();
    await Promise.resolve();
    expect(load).toHaveBeenCalledTimes(2);
    release();
    await fresh;
  });

  it("serves twenty revisits from one read, expires, and invalidates permissions", async () => {
    let emit: (event: RuntimeEvent) => void = () => {};
    const load = vi.fn().mockResolvedValue({ playerTitle: { title: "Silo" } });
    const runtime = wrapWasmRuntime({ loadPlayerTitle: load, subscribe: (listener: typeof emit) => { emit = listener; } } as unknown as VoltRuntimeLike);
    const clock = vi.spyOn(Date, "now").mockReturnValue(1_000);
    try {
      for (let i = 0; i < 20; i++) await runtime.loadPlayerTitle("shows", "silo");
      expect(load).toHaveBeenCalledTimes(1);
      clock.mockReturnValue(31_001);
      await runtime.loadPlayerTitle("shows", "silo");
      expect(load).toHaveBeenCalledTimes(2);
      emit({ kind: "data_invalidated", changedScopes: ["identity"] } as RuntimeEvent);
      await runtime.loadPlayerTitle("shows", "silo");
      expect(load).toHaveBeenCalledTimes(3);
    } finally { clock.mockRestore(); }
  });

  it("discards an old account response and cancels queued reads before they reach Rust", async () => {
    let release: (value: unknown) => void = () => {};
    const home = vi.fn(() => new Promise(resolve => { release = resolve; }));
    const title = vi.fn().mockResolvedValue({ playerTitle: {} });
    const runtime = wrapWasmRuntime({ loadPlayerHome: home, loadPlayerTitle: title, lockProfile: vi.fn() } as unknown as VoltRuntimeLike);
    const pending = runtime.loadPlayerHome();
    const pendingTitle = runtime.loadPlayerTitle("movies", "old");
    const rejected = expect(pending).rejects.toMatchObject({ name: "AbortError" });
    const rejectedTitle = expect(pendingTitle).rejects.toMatchObject({ name: "AbortError" });
    await Promise.resolve();
    const lock = runtime.lockProfile!();
    release({ playerHome: { adultTitles: true } });
    await Promise.all([rejected, rejectedTitle, lock]);
    expect(title).not.toHaveBeenCalled();
    await runtime.loadPlayerTitle("movies", "new");
    expect(title).toHaveBeenCalledTimes(1);
  });

  it("reads again, without an error, when someone else's account changes during a read", async () => {
    let emit: (event: RuntimeEvent) => void = () => {};
    const releases: Array<(value: unknown) => void> = [];
    const home = vi.fn(() => new Promise(resolve => { releases.push(resolve); }));
    const title = vi.fn().mockResolvedValue({ playerTitle: { title: "Silo" } });
    const runtime = wrapWasmRuntime({ loadPlayerHome: home, loadPlayerTitle: title, subscribe: (listener: typeof emit) => { emit = listener; } } as unknown as VoltRuntimeLike);
    const pending = runtime.loadPlayerHome();
    const queued = runtime.loadPlayerTitle("shows", "silo");
    await vi.waitFor(() => expect(releases).toHaveLength(1));
    emit({ kind: "data_invalidated", changedScopes: ["identity"] } as RuntimeEvent);
    releases[0]({ playerHome: { stale: true } });
    await vi.waitFor(() => expect(releases).toHaveLength(2));
    releases[1]({ playerHome: { stale: false } });
    await expect(pending).resolves.toEqual({ playerHome: { stale: false } });
    await expect(queued).resolves.toEqual({ playerTitle: { title: "Silo" } });
    expect(title).toHaveBeenCalledTimes(1);
  });

  it("normalizes nested wasm-style maps into plain objects", () => {
    const value = new Map<string, unknown>([
      [
        "ownerBootstrapStatus",
        new Map<string, unknown>([
          ["allowed", true],
        ]),
      ],
    ]);

    expect(normalizeFromWasm(value)).toEqual({
      ownerBootstrapStatus: { allowed: true },
    });
  });

  it("wraps runtime snapshots and subscribed events", async () => {
    let subscribed: (event: unknown) => void = () => { throw new Error("runtime was not subscribed"); };
    const runtime = wrapWasmRuntime({
      subscribe(listener: (event: RuntimeEvent) => void) {
        subscribed = listener as (event: unknown) => void;
        return 1;
      },
      unsubscribe: vi.fn(),
      authSnapshot: () =>
        new Map<string, unknown>([
          ["is_authenticated", true],
          ["viewer", null],
          ["access", new Map<string, unknown>([["global", []], ["libraries", []], ["devices", []], ["sessions", []]])],
          ["session", null],
          ["access_token", "token"],
          ["access_token_expires_at_ms", 123],
        ]),
      connectionSnapshot: () =>
        new Map<string, unknown>([
          ["state", "ready"],
          ["last_error", null],
          ["invalidated_scopes", []],
        ]),
      playerShellSnapshot: () => new Map<string, unknown>([["state", "idle"]]),
      loadOwnerBootstrapStatus: async () =>
        new Map<string, unknown>([["ownerBootstrapStatus", new Map<string, unknown>([["allowed", false]])]]),
      maybeRestoreBrowserSession: vi.fn(async () => false),
      bootstrapOwnerBrowser: vi.fn(),
      signInBrowser: vi.fn(),
      refreshBrowserSession: vi.fn(),
      signOutBrowser: vi.fn(),
      loadViewer: vi.fn(),
      loadAuthProviders: vi.fn(),
      loadUsers: vi.fn(),
      loadUser: vi.fn(),
      loadSessions: vi.fn(),
      loadLibraryRoots: vi.fn(),
      loadLibraryIngestCandidates: vi.fn(),
      loadMovies: vi.fn(),
      loadMovie: vi.fn(),
      loadSeriesList: vi.fn(),
      loadSeriesDetail: vi.fn(),
      loadPlaybackBookmark: vi.fn(),
      playbackDecision: vi.fn(),
      loadActivePlaybackSessions: vi.fn(),
      loadActivePlaybackSessionsForPlayable: vi.fn(),
      loadPlaybackSession: vi.fn(),
      startPlayback: vi.fn(),
      seekPlaybackSession: vi.fn(),
      reportPlaybackProgress: vi.fn(),
      pingPlaybackSession: vi.fn(),
      endPlaybackSession: vi.fn(),
      loadAuditLog: vi.fn(),
      loadOperationsDashboard: vi.fn(),
      loadEventLogStats: vi.fn(),
      loadResourceHistory: vi.fn(),
      loadRequestHistory: vi.fn(),
      setUserDisplayName: vi.fn(),
      setUserRole: vi.fn(),
      setUserDisabled: vi.fn(),
      setUserPolicy: vi.fn(),
      changeMyPassword: vi.fn(),
      setUserPassword: vi.fn(),
      revokeUserSessions: vi.fn(),
      rotateJwtSigningKey: vi.fn(),
      addLibraryRoot: vi.fn(),
      scanLibraryRoot: vi.fn(),
      probePendingLibrarySources: vi.fn(),
      resolvePendingLibraryMetadata: vi.fn(),
      derivePendingSubtitleArtifacts: vi.fn(),
      derivePendingTrickplayArtifacts: vi.fn(),
      setPlayerShellUnavailable: vi.fn(),
      setPlayerShellIdle: vi.fn(),
      subscriptionsUrl: vi.fn(() => "ws://example.test/graphql"),
      dispose: vi.fn(),
    } as unknown as VoltRuntimeLike);

    expect(runtime.authSnapshot().is_authenticated).toBe(true);
    expect(
      (await runtime.loadOwnerBootstrapStatus()) as { ownerBootstrapStatus: { allowed: boolean } },
    ).toEqual({
      ownerBootstrapStatus: { allowed: false },
    });

    const listener = vi.fn();
    runtime.subscribe(listener);
    subscribed?.(
      new Map<string, unknown>([
        ["kind", "auth_changed"],
        [
          "authSnapshot",
          new Map<string, unknown>([
            ["is_authenticated", true],
            ["viewer", null],
            ["access", new Map<string, unknown>([["global", []], ["libraries", []], ["devices", []], ["sessions", []]])],
            ["session", null],
            ["access_token", "token"],
            ["access_token_expires_at_ms", 123],
          ]),
        ],
        [
          "connectionSnapshot",
          new Map<string, unknown>([
            ["state", "ready"],
            ["last_error", null],
            ["invalidated_scopes", []],
          ]),
        ],
        ["playerShellSnapshot", new Map<string, unknown>([["state", "idle"]])],
      ]),
    );

    expect(listener).toHaveBeenCalledWith({
      kind: "auth_changed",
      authSnapshot: {
        is_authenticated: true,
        viewer: null,
        access: { global: [], libraries: [], devices: [], sessions: [] },
        session: null,
        access_token: "token",
        access_token_expires_at_ms: 123,
      },
      connectionSnapshot: {
        state: "ready",
        last_error: null,
        invalidated_scopes: [],
      },
      playerShellSnapshot: { state: "idle" },
    });
  });

  it("serializes async wasm runtime method calls to avoid aliasing", async () => {
    const callOrder: string[] = [];
    let activeCalls = 0;
    const runtime = wrapWasmRuntime({
      subscribe: vi.fn(),
      unsubscribe: vi.fn(),
      authSnapshot: () => ({
        is_authenticated: false,
        viewer: null,
        access: { global: [], libraries: [], devices: [], sessions: [] },
        session: null,
        access_token: null,
        access_token_expires_at_ms: null,
      }),
      connectionSnapshot: () => ({
        state: "signed_out",
        last_error: null,
        invalidated_scopes: [],
      }),
      playerShellSnapshot: () => ({ state: "unauthenticated" }),
      loadOwnerBootstrapStatus: vi.fn(async () => {
        activeCalls += 1;
        callOrder.push(`bootstrap:start:${activeCalls}`);
        expect(activeCalls).toBe(1);
        await Promise.resolve();
        activeCalls -= 1;
        callOrder.push("bootstrap:end");
        return { ownerBootstrapStatus: { allowed: true } };
      }),
      loadAuthProviders: vi.fn(async () => {
        activeCalls += 1;
        callOrder.push(`providers:start:${activeCalls}`);
        expect(activeCalls).toBe(1);
        activeCalls -= 1;
        callOrder.push("providers:end");
        return { authProviders: ["LOCAL_PASSWORD"] };
      }),
      maybeRestoreBrowserSession: vi.fn(async () => false),
      bootstrapOwnerBrowser: vi.fn(),
      signInBrowser: vi.fn(),
      refreshBrowserSession: vi.fn(),
      signOutBrowser: vi.fn(),
      loadViewer: vi.fn(),
      loadUsers: vi.fn(),
      loadUser: vi.fn(),
      loadSessions: vi.fn(),
      loadLibraryRoots: vi.fn(),
      loadLibraryIngestCandidates: vi.fn(),
      loadMovies: vi.fn(),
      loadMovie: vi.fn(),
      loadSeriesList: vi.fn(),
      loadSeriesDetail: vi.fn(),
      loadPlaybackBookmark: vi.fn(),
      playbackDecision: vi.fn(),
      loadActivePlaybackSessions: vi.fn(),
      loadActivePlaybackSessionsForPlayable: vi.fn(),
      loadPlaybackSession: vi.fn(),
      startPlayback: vi.fn(),
      seekPlaybackSession: vi.fn(),
      reportPlaybackProgress: vi.fn(),
      pingPlaybackSession: vi.fn(),
      endPlaybackSession: vi.fn(),
      loadAuditLog: vi.fn(),
      loadOperationsDashboard: vi.fn(),
      loadEventLogStats: vi.fn(),
      loadResourceHistory: vi.fn(),
      loadRequestHistory: vi.fn(),
      setUserDisplayName: vi.fn(),
      setUserRole: vi.fn(),
      setUserDisabled: vi.fn(),
      setUserPolicy: vi.fn(),
      changeMyPassword: vi.fn(),
      setUserPassword: vi.fn(),
      revokeUserSessions: vi.fn(),
      rotateJwtSigningKey: vi.fn(),
      addLibraryRoot: vi.fn(),
      scanLibraryRoot: vi.fn(),
      probePendingLibrarySources: vi.fn(),
      resolvePendingLibraryMetadata: vi.fn(),
      derivePendingSubtitleArtifacts: vi.fn(),
      derivePendingTrickplayArtifacts: vi.fn(),
      setPlayerShellUnavailable: vi.fn(),
      setPlayerShellIdle: vi.fn(),
      subscriptionsUrl: vi.fn(() => "ws://example.test/graphql"),
      dispose: vi.fn(),
    } as unknown as VoltRuntimeLike);

    const [providers, bootstrap] = await Promise.all([
      runtime.loadAuthProviders(),
      runtime.loadOwnerBootstrapStatus(),
    ]);

    expect(providers).toEqual({ authProviders: ["LOCAL_PASSWORD"] });
    expect(bootstrap).toEqual({ ownerBootstrapStatus: { allowed: true } });
    expect(callOrder).toEqual([
      "providers:start:1",
      "providers:end",
      "bootstrap:start:1",
      "bootstrap:end",
    ]);
  });
});

describe("browse response cache", () => {
  it("reuses a fresh page but refreshes after data changes or sign-out", async () => {
    let emit: (event: RuntimeEvent) => void = () => {};
    const load = vi.fn(async () => ({ playerLibrary: { items: [load.mock.calls.length] } }));
    const runtime = wrapWasmRuntime({ subscribe: (listener: typeof emit) => { emit = listener; },
      loadPlayerLibrary: load, signOutBrowser: async () => true,
    } as unknown as VoltRuntimeLike);
    await runtime.loadPlayerLibrary("shows");
    await runtime.loadPlayerLibrary("shows");
    expect(load).toHaveBeenCalledTimes(1);
    emit({ kind: "data_invalidated" } as RuntimeEvent);
    await runtime.loadPlayerLibrary("shows");
    expect(load).toHaveBeenCalledTimes(2);
    await runtime.signOutBrowser();
    await runtime.loadPlayerLibrary("shows");
    expect(load).toHaveBeenCalledTimes(3);
  });
  it("doesn't store a stale in-flight response after an invalidation", async () => {
    let emit: (event: RuntimeEvent) => void = () => {};
    let resolve: (value: unknown) => void = () => {};
    const load = vi.fn().mockImplementationOnce(() => new Promise(done => { resolve = done; }))
      .mockResolvedValue({ playerHome: { fresh: true } });
    const runtime = wrapWasmRuntime({ subscribe: (listener: typeof emit) => { emit = listener; }, loadPlayerHome: load } as unknown as VoltRuntimeLike);
    const old = runtime.loadPlayerHome();
    await Promise.resolve();
    emit({ kind: "data_invalidated" } as RuntimeEvent);
    resolve({ playerHome: { fresh: false } });
    await old;
    expect(await runtime.loadPlayerHome()).toEqual({ playerHome: { fresh: true } });
    expect(load).toHaveBeenCalledTimes(2);
  });
});
