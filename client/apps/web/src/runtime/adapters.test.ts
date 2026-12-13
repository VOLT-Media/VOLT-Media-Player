import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createClient } from "graphql-ws";
import type Hls from "hls.js";

import {
  BrowserPlaybackAdapter,
  BrowserStorageAdapter,
  BrowserTransportAdapter,
  managedWatchStreams,
  subscriptionConnectionParams,
} from "./adapters";

it("seeks only within the attached lease and a continuous buffered range", () => {
  const video = document.createElement("video");
  video.dataset.playbackLease = "active";
  Object.defineProperty(video, "buffered", { value: {
    length: 2, start: (i: number) => [0, 12][i], end: (i: number) => [8, 20][i],
  } });
  document.body.append(video);
  try {
    const adapter = new BrowserPlaybackAdapter();
    expect(adapter.trySeekBuffered("old", 4000)).toBe(false);
    expect(adapter.trySeekBuffered("active", 9000)).toBe(false);
    expect(adapter.trySeekBuffered("active", 19999)).toBe(false);
    expect(adapter.trySeekBuffered("active", 13000)).toBe(true);
    expect(video.currentTime).toBe(13);
  } finally { video.remove(); }
});

it("seeks within a published EVENT fragment before it is buffered", () => {
  const video = document.createElement("video");
  video.dataset.playbackLease = "active";
  Object.defineProperty(video, "seekable", { value: {
    length: 1, start: () => 0, end: () => 11.5,
  } });
  const latestLevelDetails = {
    type: "EVENT",
    fragments: [
      { start: 6, end: 8 },
      { start: 8, end: 10, gap: true },
      { start: 10, end: 12 },
    ],
  };
  managedWatchStreams.set(video, { latestLevelDetails } as unknown as Hls);
  document.body.append(video);
  try {
    const adapter = new BrowserPlaybackAdapter();
    expect(adapter.trySeekBuffered("old", 10_100)).toBe(false);
    expect(adapter.trySeekBuffered("active", 5000)).toBe(false);
    expect(adapter.trySeekBuffered("active", 9000)).toBe(false);
    expect(adapter.trySeekBuffered("active", 11_600)).toBe(false);
    expect(adapter.trySeekBuffered("active", 20_000)).toBe(false);
    expect(adapter.trySeekBuffered("active", 10_100)).toBe(true);
    expect(video.currentTime).toBe(10.1);
    latestLevelDetails.type = "VOD";
    expect(adapter.trySeekBuffered("active", 10_500)).toBe(false);
  } finally {
    managedWatchStreams.delete(video);
    video.remove();
  }
});

vi.mock("graphql-ws", () => ({
  createClient: vi.fn(),
}));

describe("BrowserTransportAdapter", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it.each([
    ["Mozilla/5.0 VIDAA/7.0", true],
    ["Mozilla/5.0 (SMART-TV; Linux; Tizen 6.5)", true],
    ["Mozilla/5.0 (Windows NT 10.0; Win64; x64)", false],
    ["Mozilla/5.0 (Linux; Android 12; Hisense E50)", false],
  ])("selects the appropriate event feed for %s", (userAgent, playerOnly) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
    expect(new BrowserTransportAdapter("http://127.0.0.1:7070").playerOnly).toBe(playerOnly);
  });

  it("normalizes wasm-style map requests before posting graphql", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(
        new Response(JSON.stringify({ data: { ok: true } }), {
          headers: { "content-type": "application/json" },
          status: 200,
        }),
      );

    const request = new Map<string, unknown>([
      ["query", "mutation Example($input: String!) { example(input: $input) }"],
      ["variables", new Map([["input", "value"]])],
      ["access_token", "secret-token"],
    ]);

    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    await adapter.execute(request as never);

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0]!;
    expect(url).toBe("http://127.0.0.1:7070/graphql");
    expect((init as RequestInit).headers).toMatchObject({
      authorization: "Bearer secret-token",
      "content-type": "application/json",
    });
    expect(JSON.parse((init as RequestInit).body as string)).toEqual({
      query: "mutation Example($input: String!) { example(input: $input) }",
      variables: { input: "value" },
    });
  });

  it("uses the wasm supplied admin event subscription query", () => {
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(
      (_request: unknown, _sink: { next: (payload: unknown) => void }) =>
        unsubscribe,
    );
    vi.mocked(createClient).mockReturnValue({ subscribe } as never);

    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    const callback = vi.fn();
    const query = `
      subscription FromClientCore {
        events {
          topic
        }
      }
    `;

    const dispose = adapter.subscribeEvents(
      new Map<string, unknown>([
        ["accessToken", "admin-token"],
        ["query", query],
      ]) as never,
      callback,
    );

    expect(createClient).toHaveBeenCalledWith({
      url: "ws://127.0.0.1:7070/graphql",
      connectionParams: {
        accessToken: "admin-token",
      },
    });
    expect(subscribe).toHaveBeenCalledTimes(1);
    const [request, sink] = subscribe.mock.calls[0]!;
    expect(request).toEqual({ query });

    sink.next({ data: { events: { topic: "library.root_added" } } });

    expect(callback).toHaveBeenCalledWith({ topic: "library.root_added" });

    dispose();

    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it("uses the wasm supplied client invalidation subscription query", () => {
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(
      (_request: unknown, _sink: { next: (payload: unknown) => void }) =>
        unsubscribe,
    );
    vi.mocked(createClient).mockReturnValue({ subscribe } as never);

    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    const callback = vi.fn();
    const query = `
      subscription FromClientCore {
        clientInvalidations {
          sequence
        }
      }
    `;

    const dispose = adapter.subscribeClientInvalidations(
      new Map<string, unknown>([
        ["accessToken", "client-token"],
        ["query", query],
      ]) as never,
      callback,
    );

    expect(createClient).toHaveBeenCalledWith({
      url: "ws://127.0.0.1:7070/graphql",
      connectionParams: {
        accessToken: "client-token",
      },
    });
    expect(subscribe).toHaveBeenCalledTimes(1);
    const [request, sink] = subscribe.mock.calls[0]!;
    expect(request).toEqual({ query });

    sink.next({ data: { clientInvalidations: { sequence: 12 } } });

    expect(callback).toHaveBeenCalledWith({ sequence: 12 });

    dispose();

    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });
});

describe("BrowserStorageAdapter", () => {
  const storage = new Map<string, string>();

  beforeEach(() => {
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: {
        clear() {
          storage.clear();
        },
        getItem(key: string) {
          return storage.get(key) ?? null;
        },
        removeItem(key: string) {
          storage.delete(key);
        },
        setItem(key: string, value: string) {
          storage.set(key, value);
        },
      },
    });
  });

  afterEach(() => {
    window.localStorage.clear();
  });

  it("normalizes wasm-style map payloads before writing storage", async () => {
    const adapter = new BrowserStorageAdapter();
    await adapter.setItem(
      new Map([
        ["key", "session-hint"],
        ["value", "1"],
      ]) as never,
    );

    expect(window.localStorage.getItem("session-hint")).toBe("1");
  });
});

describe("BrowserTransportAdapter client authorisation", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("reads the public handshake with browser credentials", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      new Response(
        JSON.stringify({ product: "volt", protocol: 1, clientAuthorization: "pending", ownerSetupRequired: null }),
        { status: 200 },
      ),
    );

    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    await expect(adapter.handshake()).resolves.toMatchObject({ clientAuthorization: "pending" });

    const [url, init] = fetchSpy.mock.calls[0]!;
    expect(url).toBe("http://127.0.0.1:7070/api/volt/handshake");
    await adapter.handshake({ clientDeviceId: "volt-web-abc" });
    expect(fetchSpy.mock.calls[1]![0]).toBe(
      "http://127.0.0.1:7070/api/volt/handshake?clientDeviceId=volt-web-abc",
    );
    expect((init as RequestInit).credentials).toBe("include");
  });

  it("reports servers without a handshake", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("nope", { status: 404 }));
    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    await expect(adapter.handshake()).rejects.toThrow(/Not a Volt server/);
  });

  it("sends an explicit client token as X-Volt-Client", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(new Response(JSON.stringify({ data: {} }), { status: 200 }));
    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    await adapter.execute({ query: "{ ok }", variables: {}, client_token: "client-token" });

    expect((fetchSpy.mock.calls[0]![1] as RequestInit).headers).toMatchObject({
      "X-Volt-Client": "client-token",
    });
  });

  it("turns a bare 401 into a CLIENT_NOT_AUTHORIZED GraphQL error", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response("CLIENT_NOT_AUTHORIZED", { status: 401 }),
    );
    const adapter = new BrowserTransportAdapter("http://127.0.0.1:7070");
    const result = (await adapter.execute({ query: "{ ok }", variables: {} })) as {
      errors: Array<{ extensions: { code: string } }>;
    };
    expect(result.errors[0]!.extensions.code).toBe("CLIENT_NOT_AUTHORIZED");
  });

  it("adds the client token to websocket connection params only when present", () => {
    expect(subscriptionConnectionParams({ accessToken: "a", query: "" })).toEqual({ accessToken: "a" });
    expect(
      subscriptionConnectionParams({ accessToken: "a", query: "", clientToken: "c" }),
    ).toEqual({ accessToken: "a", clientToken: "c" });
  });
});
