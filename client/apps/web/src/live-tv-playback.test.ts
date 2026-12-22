import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { waitForLivePlaylist } from "./live-tv-playback";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const controller = () => new AbortController();
it("retries a starting encoder, then accepts its playlist", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(new Response(null, { status: 503 }))
    .mockResolvedValue(new Response("#EXTM3U"));
  vi.stubGlobal("fetch", fetcher);
  const ready = waitForLivePlaylist(
    "/media/live-tv/test/index.m3u8",
    controller().signal,
  );
  await vi.advanceTimersByTimeAsync(500);
  await ready;
  expect(fetcher).toHaveBeenCalledTimes(2);
});
it("reports a permanent tuner failure immediately without retrying", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValue(
      new Response(
        JSON.stringify({
          error:
            "This channel is no longer available from the tuner. Refresh the guide.",
        }),
        { status: 502 },
      ),
    );
  vi.stubGlobal("fetch", fetcher);
  await expect(
    waitForLivePlaylist("/test", controller().signal),
  ).rejects.toThrow("no longer available");
  expect(fetcher).toHaveBeenCalledOnce();
});
it.each([404, 410, 401, 403])(
  "does not retry an ended or unauthorized session (%i)",
  async (status) => {
    const fetcher = vi.fn().mockResolvedValue(new Response(null, { status }));
    vi.stubGlobal("fetch", fetcher);
    await expect(
      waitForLivePlaylist("/test", controller().signal),
    ).rejects.toThrow(
      status === 401 || status === 403 ? "Sign in again" : "session has ended",
    );
    expect(fetcher).toHaveBeenCalledOnce();
  },
);
it("cancels a pending retry when a viewer leaves", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValue(new Response(null, { status: 503 }));
  vi.stubGlobal("fetch", fetcher);
  const abort = controller();
  const ready = waitForLivePlaylist("/test", abort.signal);
  const rejected = expect(ready).rejects.toMatchObject({ name: "AbortError" });
  await vi.advanceTimersByTimeAsync(100);
  abort.abort();
  await rejected;
  expect(fetcher).toHaveBeenCalledOnce();
});
it("bounds retries when the tuner never becomes ready", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(new Response(null, { status: 503 })),
  );
  const ready = expect(
    waitForLivePlaylist("/test", controller().signal),
  ).rejects.toThrow("taking too long");
  await vi.advanceTimersByTimeAsync(46_000);
  await ready;
});
it("allows a Kodi source to prepare beyond the tuner deadline and still returns permanent failures immediately", async () => {
  const started = Date.now();
  const fetcher = vi.fn(async () => Date.now() - started < 55_000
    ? new Response(null, {status:503})
    : new Response("#EXTM3U"));
  vi.stubGlobal("fetch",fetcher);
  const ready = waitForLivePlaylist("/media/live-tv/qa/index.m3u8",controller().signal,65_000);
  await vi.advanceTimersByTimeAsync(55_000);
  await ready;
  fetcher.mockResolvedValueOnce(new Response(JSON.stringify({error:"No providers available"}),{status:502}));
  const before=fetcher.mock.calls.length;
  await expect(waitForLivePlaylist("/media/live-tv/qa/index.m3u8",controller().signal,65_000)).rejects.toThrow("No providers available");
  expect(fetcher).toHaveBeenCalledTimes(before+1);
});
it("waits for a second segment so the picture does not freeze straight away", async () => {
  const one = "#EXTM3U\n#EXTINF:2,\nsegment_000000.ts\n";
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(new Response(one))
    .mockResolvedValue(new Response(`${one}#EXTINF:2,\nsegment_000001.ts\n`));
  vi.stubGlobal("fetch", fetcher);
  const ready = waitForLivePlaylist("/test", controller().signal);
  await vi.advanceTimersByTimeAsync(500);
  await ready;
  expect(fetcher).toHaveBeenCalledTimes(2);
});
it("plays with one segment when no second one arrives", async () => {
  const fetcher = vi
    .fn()
    .mockImplementation(async () => new Response("#EXTM3U\n#EXTINF:2,\na.ts\n"));
  vi.stubGlobal("fetch", fetcher);
  const ready = waitForLivePlaylist("/test", controller().signal);
  await vi.advanceTimersByTimeAsync(3_500);
  await ready;
});
