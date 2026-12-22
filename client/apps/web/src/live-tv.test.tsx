import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import {
  LiveTvNavigation,
  LiveTvPage,
  LiveTvPlayer,
  type LiveChannel,
} from "./live-tv";
import type { VoltRuntimeLike } from "./runtime/module";
import Hls from "hls.js";
import { waitForLivePlaylist } from "./live-tv-playback";
const managed = vi.hoisted(() => ({
  on: vi.fn(),
  loadSource: vi.fn(),
  attachMedia: vi.fn(),
  destroy: vi.fn(),
}));
vi.mock("./live-tv-playback", () => ({
  waitForLivePlaylist: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("hls.js", () => {
  class FakeHls {
    static isSupported = vi.fn(() => false);
    static Events = { ERROR: "error", MANIFEST_PARSED: "manifest" };
    on = managed.on;
    loadSource = managed.loadSource;
    attachMedia = managed.attachMedia;
    destroy = managed.destroy;
  }
  return { default: FakeHls };
});
const channel: LiveChannel = {
  id: "one",
  name: "Volt News",
  number: "1",
  group: "News",
  sourceName: "Living room",
  programs: [
    {
      title: "Evening News",
      description: "Today’s stories",
      startsAt: Date.now() - 10000,
      endsAt: Date.now() + 100000,
    },
  ],
};
const runtime = (overrides: Record<string, unknown>) =>
  overrides as unknown as VoltRuntimeLike;
it("lists live channels directly, shares tuner search and preserves the playback ID", async () => {
  const kodiMenu = vi.fn().mockResolvedValue({kodiMenu:[
    {id:"stable-42",name:"Sports feed",folder:false},
    {id:"movies", name:"Movies", folder:true},
  ]});
  const startLiveTv = vi.fn().mockResolvedValue({startLiveTv:{id:"session", streamUrl:"/media/live-tv/session/index.m3u8"}});
  render(<LiveTvPage runtime={runtime({loadLiveTv: async () => ({liveTv:{
    enabled:true, channels:[channel], kodiSources:[{id:"server",name:"Media room"}]}}), kodiMenu, startLiveTv})}/>);
  await screen.findByRole("button",{name:"Watch Sports feed"});
  expect(screen.queryByText("Movies")).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:"Channel details for Sports feed"}));
  expect(screen.getByRole("heading",{name:"Sports feed"})).toBeVisible();
  expect(screen.getByText("Programme listings are unavailable for this channel.")).toBeVisible();
  fireEvent.click(screen.getByRole("button",{name:"Add channel to favourites"}));
  fireEvent.click(screen.getByRole("button",{name:"Favourites"}));
  expect(screen.queryByRole("button",{name:"Watch Volt News"})).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:"Favourites"}));
  fireEvent.click(screen.getByRole("button",{name:/All channels/}));
  fireEvent.change(screen.getByRole("searchbox"), {target:{value:"Sports"}});
  expect(screen.queryByRole("button",{name:"Watch Volt News"})).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:"Watch Sports feed"}));
  await waitFor(() => expect(startLiveTv).toHaveBeenCalledWith("kodi:server:stable-42"));
  expect(kodiMenu.mock.calls).toEqual([["server","live"]]);
});
it("updates empty, partial and failed live snapshots and stops polling on exit", async () => {
  vi.useFakeTimers();
  const stream = {id:"stream", name:"Local news", folder:false};
  const kodiMenu = vi.fn()
    .mockResolvedValueOnce({kodiMenu:[]})
    .mockResolvedValueOnce({kodiMenu:[stream]})
    .mockRejectedValueOnce(new Error("Offline"))
    .mockResolvedValueOnce({kodiMenu:[]});
  try {
    await act(async () => {render(<LiveTvPage runtime={runtime({kodiMenu,
      loadLiveTv:async () => ({liveTv:{enabled:true,channels:[],kodiSources:[{id:"host",name:"Server"}]}})})}/>);});
    expect(screen.getByText(/No live channels available yet/)).toBeTruthy();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(screen.getByRole("button",{name:"Watch Local news"})).toBeTruthy();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(screen.getByRole("button",{name:"Watch Local news"})).toBeTruthy();
    expect(screen.getByText(/Retrying/)).toBeTruthy();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(screen.queryByRole("button",{name:"Watch Local news"})).toBeNull();
    cleanup();
    await act(async () => { await vi.advanceTimersByTimeAsync(10000); });
    expect(kodiMenu.mock.calls).toEqual(Array.from({length:4},()=>["host","live"]));
  } finally { cleanup(); vi.useRealTimers(); }
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(Hls.isSupported).mockReturnValue(false);
  vi.mocked(waitForLivePlaylist).mockResolvedValue(undefined);
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
    "probably",
  );
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
});
it("keeps Live TV out of navigation by default and refreshes when the setting changes", async () => {
  const loadLiveTv = vi.fn().mockResolvedValue({ liveTv: { enabled: false } });
  render(
    <MemoryRouter initialEntries={["/player/live-tv"]}>
      <LiveTvNavigation runtime={runtime({ loadLiveTv })} />
    </MemoryRouter>,
  );
  await act(async () => {});
  expect(screen.queryByRole("link")).toBeNull();
  loadLiveTv.mockResolvedValue({ liveTv: { enabled: true } });
  fireEvent(window, new Event("focus"));
  expect(await screen.findByRole("link", { name: "Live TV" })).toHaveAttribute(
    "aria-current",
    "page",
  );
  expect(loadLiveTv).toHaveBeenLastCalledWith(false);
});
it("shows a skeleton while fetching the guide, then filters server-owned channel data", async () => {
  let resolve!: (v: unknown) => void;
  const loadLiveTv = vi.fn(
    () =>
      new Promise((r) => {
        resolve = r;
      }),
  );
  render(<LiveTvPage runtime={runtime({ loadLiveTv })} />);
  expect(screen.getByRole("status")).toHaveAttribute(
    "aria-label",
    "Loading TV guide",
  );
  await act(async () =>
    resolve({
      liveTv: {
        enabled: true,
        provider: { name: "Pluto TV", url: "https://pluto.tv/" },
        channels: [channel],
      },
    }),
  );
  expect(screen.getByRole("heading",{name:"Evening News"})).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button",{name:/All channels/}));
  expect(screen.getByRole("link", { name: /Pluto TV/ })).toHaveAttribute(
    "href",
    "https://pluto.tv/",
  );
  expect(document.querySelector("iframe")).toBeNull();
  fireEvent.change(screen.getByRole("searchbox"), {
    target: { value: "sports" },
  });
  expect(screen.queryByRole("button", { name: "Watch Volt News" })).toBeNull();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "1" } });
  expect(
    screen.getByRole("button", { name: "Watch Volt News" }),
  ).toBeInTheDocument();
});
it("finds a channel without typing its accents", async () => {
  const channels = [channel, { ...channel, id: "tele", name: "Télé Québec", number: "9" }];
  render(<LiveTvPage runtime={runtime({ loadLiveTv: vi.fn().mockResolvedValue({ liveTv: { enabled: true, channels } }) })} />);
  fireEvent.click(await screen.findByRole("button", { name: /All channels/ }));
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "tele quebec" } });
  expect(screen.getByRole("button", { name: "Watch Télé Québec" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Watch Volt News" })).toBeNull();
});
it("plays a Volt stream and releases the tuner on close", async () => {
  const startLiveTv = vi.fn().mockResolvedValue({
      startLiveTv: {
        id: "session",
        streamUrl: "/media/live-tv/session/index.m3u8",
      },
    }),
    stopLiveTv = vi.fn().mockResolvedValue(true);
  const { unmount } = render(
    <LiveTvPlayer
      runtime={runtime({ startLiveTv, stopLiveTv })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  await waitFor(() =>
    expect(document.querySelector("video")).toHaveAttribute(
      "src",
      "/media/live-tv/session/index.m3u8",
    ),
  );
  expect(startLiveTv).toHaveBeenCalledWith("one");
  expect(document.querySelector("video")).toHaveAttribute("controls");
  unmount();
  expect(stopLiveTv).toHaveBeenCalledWith("session");
});
it("opens current programmes fullscreen, steps channels and restores the guide cell on Back", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  const play = vi.mocked(HTMLMediaElement.prototype.play);
  play.mockRejectedValueOnce(new DOMException("Autoplay blocked", "NotAllowedError"));
  const stopLiveTv = vi.fn().mockResolvedValue(true);
  const startLiveTv = vi.fn().mockResolvedValue({
    startLiveTv: { id: "session", streamUrl: "/media/live-tv/session/index.m3u8" },
  });
  const upcoming = { ...channel.programs[0], title: "Weather", startsAt: Date.now() + 101000, endsAt: Date.now() + 601000 };
  const secondChannel = { ...channel, id: "two", name: "Volt Sports", programs: [] };
  render(<LiveTvPage runtime={runtime({
    loadLiveTv: async () => ({ liveTv: { enabled: true, channels: [
      { ...channel, programs: [...channel.programs, upcoming] }, secondChannel,
    ] } }), startLiveTv, stopLiveTv,
  })} />);
  const watch = await screen.findByRole("button", { name: /^Evening News,/ });
  fireEvent.click(watch);
  const dialog = screen.getByRole("dialog", { name: "Volt News live playback" });
  const transport = screen.getByRole("button", { name: "Play live channel" });
  const video = document.querySelector("video")!;
  expect(dialog).toHaveFocus();
  expect(dialog).toHaveClass("live-tv-fullscreen");
  expect(dialog).toHaveTextContent("Up next · Weather");
  expect(video).not.toHaveAttribute("controls");
  await waitFor(() => expect(transport).toBeEnabled());
  // The focus follows just after the button can be used.
  await waitFor(() => expect(transport).toHaveFocus());
  fireEvent.click(transport);
  expect(play).toHaveBeenCalledTimes(2);

  vi.spyOn(video, "paused", "get").mockReturnValue(false);
  fireEvent.playing(video);
  fireEvent.click(screen.getByRole("button", { name: "Pause live channel" }));
  expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
  fireEvent.keyDown(transport, { key: "ChannelUp" });
  expect(await screen.findByRole("dialog", { name: "Volt Sports live playback" })).toHaveFocus();
  expect(startLiveTv).toHaveBeenCalledWith("two");
  fireEvent.keyDown(document.activeElement!, { key: "ChannelDown" });
  expect(await screen.findByRole("dialog", { name: "Volt News live playback" })).toBeVisible();
  fireEvent.keyDown(document.activeElement!, { key: "BrowserBack" });
  expect(watch).toHaveFocus();
  expect(document.querySelector("video")).toBeNull();
  expect(stopLiveTv).toHaveBeenCalledWith("session");
});
it("hides the TV live overlay after four seconds and focuses Play/Pause when reopened", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  render(<LiveTvPlayer runtime={runtime({
    startLiveTv: async () => ({ startLiveTv: { id: "overlay", streamUrl: "/media/live-tv/overlay/index.m3u8" } }),
  })} channel={channel} onClose={() => {}} />);
  const video = document.querySelector("video")!;
  await waitFor(() => expect(video).toHaveAttribute("src"));
  vi.useFakeTimers();
  try {
    fireEvent.playing(video);
    expect(screen.getByRole("button", { name: "Pause live channel" })).toHaveFocus();
    await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
    const stage = screen.getByRole("dialog");
    expect(stage).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Pause live channel" })).toBeNull();
    fireEvent.keyDown(stage, { key: "ArrowUp" });
    expect(screen.getByRole("button", { name: "Pause live channel" })).toHaveFocus();
  } finally {
    cleanup();
    vi.useRealTimers();
  }
});
it("only exposes TV timeshift in a real live seekable window", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  render(<LiveTvPlayer runtime={runtime({
    startLiveTv: async () => ({ startLiveTv: { id: "timeshift", streamUrl: "/media/live-tv/timeshift/index.m3u8" } }),
  })} channel={channel} onClose={() => {}} />);
  const video = document.querySelector("video")!;
  await waitFor(() => expect(video).toHaveAttribute("src"));
  video.currentTime = 115;
  let length = 0;
  vi.spyOn(video, "seekable", "get").mockReturnValue({
    get length() { return length; }, start: () => 100, end: () => 120,
  });
  vi.spyOn(video, "duration", "get").mockReturnValue(Infinity);
  fireEvent.timeUpdate(video);
  expect(screen.queryByRole("slider")).toBeNull();
  length = 1;
  fireEvent.timeUpdate(video);
  expect(screen.getByRole("slider", { name: "Live timeline" })).toHaveAttribute("min", "100");
  fireEvent.keyDown(screen.getByRole("dialog"), { key: "MediaRewind" });
  expect(video.currentTime).toBe(105);
  fireEvent.click(screen.getByRole("button", { name: "Return to Live" }));
  expect(video.currentTime).toBe(118);
  expect(screen.queryByRole("button", { name: "Return to Live" })).toBeNull();
  length = 0;
  fireEvent.timeUpdate(video);
  expect(screen.queryByRole("slider")).toBeNull();
});
it("releases a tuner if the user leaves before its start request finishes", async () => {
  let resolve!: (v: unknown) => void;
  const stopLiveTv = vi.fn().mockResolvedValue(true);
  const { unmount } = render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: () =>
          new Promise((r) => {
            resolve = r;
          }),
        stopLiveTv,
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  unmount();
  await act(async () =>
    resolve({
      startLiveTv: { id: "late", streamUrl: "/media/live-tv/late/index.m3u8" },
    }),
  );
  expect(stopLiveTv).toHaveBeenCalledWith("late");
});
it("rejects a foreign playback URL and reports a useful error", async () => {
  render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: async () => ({
          startLiveTv: { id: "bad", streamUrl: "http://tuner/auto/v1" },
        }),
        stopLiveTv: async () => true,
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "channel address is unavailable",
  );
  expect(document.querySelector("video")).not.toHaveAttribute("src");
});

it("waits for a ready playlist and uses managed HLS even if Chromium advertises native HLS", async () => {
  vi.mocked(Hls.isSupported).mockReturnValue(true);
  let ready!: () => void;
  vi.mocked(waitForLivePlaylist).mockImplementationOnce(
    () =>
      new Promise<void>((r) => {
        ready = r;
      }),
  );
  const { unmount } = render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: async () => ({
          startLiveTv: {
            id: "ready",
            streamUrl: "/media/live-tv/ready/index.m3u8",
          },
        }),
        stopLiveTv: vi.fn().mockResolvedValue(true),
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  await waitFor(() => expect(waitForLivePlaylist).toHaveBeenCalled());
  expect(document.querySelector("video")).not.toHaveAttribute("src");
  expect(Hls.isSupported).not.toHaveBeenCalled();
  await act(async () => ready());
  expect(Hls.isSupported).toHaveBeenCalled();
  expect(document.querySelector("video")).not.toHaveAttribute("src");
  expect(managed.loadSource).toHaveBeenCalledWith(
    "/media/live-tv/ready/index.m3u8",
  );
  expect(managed.attachMedia).toHaveBeenCalledWith(
    document.querySelector("video"),
  );
  unmount();
  expect(managed.destroy).toHaveBeenCalledOnce();
});

it("keeps Safari on native HLS after the playlist is ready", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(
    "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 Version/18.0 Mobile Safari/604.1",
  );
  vi.mocked(Hls.isSupported).mockReturnValue(true);
  render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: async () => ({
          startLiveTv: {
            id: "safari",
            streamUrl: "/media/live-tv/safari/index.m3u8",
          },
        }),
        stopLiveTv: vi.fn().mockResolvedValue(true),
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  await waitFor(() =>
    expect(document.querySelector("video")).toHaveAttribute(
      "src",
      "/media/live-tv/safari/index.m3u8",
    ),
  );
  expect(managed.attachMedia).not.toHaveBeenCalled();
});

it("cancels playlist preparation when leaving and never attaches an abandoned channel", async () => {
  let ready!: () => void;
  let signal!: AbortSignal;
  vi.mocked(waitForLivePlaylist).mockImplementationOnce((_url, s) => {
    signal = s;
    return new Promise<void>((r) => {
      ready = r;
    });
  });
  const stopLiveTv = vi.fn().mockResolvedValue(true);
  const { unmount } = render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: async () => ({
          startLiveTv: {
            id: "cancel",
            streamUrl: "/media/live-tv/cancel/index.m3u8",
          },
        }),
        stopLiveTv,
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  await waitFor(() => expect(waitForLivePlaylist).toHaveBeenCalled());
  unmount();
  expect(signal.aborted).toBe(true);
  await act(async () => ready());
  expect(managed.attachMedia).not.toHaveBeenCalled();
  expect(stopLiveTv).toHaveBeenCalledWith("cancel");
});

it("reports startup errors and retries with a fresh server session", async () => {
  vi.mocked(waitForLivePlaylist).mockRejectedValueOnce(
    new Error("Stream unavailable (HTTP 503)"),
  );
  const startLiveTv = vi.fn().mockResolvedValue({
    startLiveTv: {
      id: "retry",
      streamUrl: "/media/live-tv/retry/index.m3u8",
    },
  });
  const stopLiveTv = vi.fn().mockResolvedValue(true);
  const onUnavailable = vi.fn();
  render(
    <LiveTvPlayer
      runtime={runtime({ startLiveTv, stopLiveTv })}
      channel={channel}
      onClose={() => {}}
      onUnavailable={onUnavailable}
    />,
  );
  expect(await screen.findByRole("alert")).toHaveTextContent("HTTP 503");
  expect(onUnavailable).toHaveBeenCalledOnce();
  expect(stopLiveTv).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Retry channel" }));
  await waitFor(() => expect(startLiveTv).toHaveBeenCalledTimes(2));
  expect(stopLiveTv).toHaveBeenCalledWith("retry");
  expect(stopLiveTv).toHaveBeenCalledTimes(1);
  await waitFor(() =>
    expect(document.querySelector("video")).toHaveAttribute(
      "src",
      "/media/live-tv/retry/index.m3u8",
    ),
  );
});

it("refreshes the tuner guide explicitly without blanking existing channels", async () => {
  const loadLiveTv = vi
    .fn()
    .mockResolvedValue({ liveTv: { enabled: true, channels: [channel] } });
  render(<LiveTvPage runtime={runtime({ loadLiveTv })} />);
  await screen.findByRole("heading",{name:"Evening News"});
  fireEvent.click(screen.getByRole("button",{name:/All channels/}));
  expect(loadLiveTv).toHaveBeenLastCalledWith(true, false);
  fireEvent.click(screen.getByRole("button", { name: "Refresh guide" }));
  await waitFor(() => expect(loadLiveTv).toHaveBeenLastCalledWith(true, true));
  expect(screen.getByRole("heading",{name:"Evening News"})).toBeInTheDocument();
});
it("plays a recording from the start without calling it live", async () => {
  const startLiveTv = vi.fn().mockRejectedValue({ message: "The recording's file is no longer in the recordings folder" });
  render(
    <LiveTvPlayer
      runtime={runtime({ startLiveTv })}
      channel={{ ...channel, id: "recording:7", name: "Evening News" }}
      recording
      onClose={() => {}}
    />,
  );
  // The server's own reason is shown, even when it isn't an Error object.
  expect(await screen.findByRole("alert")).toHaveTextContent("no longer in the recordings folder");
  expect(startLiveTv).toHaveBeenCalledWith("recording:7");
  expect(screen.queryByText("LIVE")).toBeNull();
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
});

it("hands the tuner back when the page is closed", async () => {
  const stopLiveTv = vi.fn().mockResolvedValue(true);
  render(
    <LiveTvPlayer
      runtime={runtime({
        startLiveTv: async () => ({
          startLiveTv: { id: "closing", streamUrl: "/media/live-tv/closing/index.m3u8" },
        }),
        stopLiveTv,
      })}
      channel={channel}
      onClose={() => {}}
    />,
  );
  await waitFor(() => expect(waitForLivePlaylist).toHaveBeenCalled());
  act(() => { window.dispatchEvent(new Event("pagehide")); });
  expect(stopLiveTv).toHaveBeenCalledWith("closing");
});

describe("in the VOLT apps", () => {
  const bridge = () => ({ profile: vi.fn(() => "{}"), load: vi.fn(), play: vi.fn(), pause: vi.fn(), seek: vi.fn(), setRate: vi.fn(), stop: vi.fn() });
  const report = (state: Parameters<NonNullable<Window["__voltNativeVideo"]>>[0]) => act(async () => window.__voltNativeVideo?.(state));
  const sessions = () => {
    let count = 0;
    return vi.fn(async () => ({ startLiveTv: { id: `s${++count}`, streamUrl: `/media/live-tv/s${count}/index.m3u8` } }));
  };
  afterEach(() => { cleanup(); delete window.VoltNativeVideo; });

  async function open(props: Partial<Parameters<typeof LiveTvPlayer>[0]> = {}) {
    const native = window.VoltNativeVideo = bridge();
    const startLiveTv = sessions(), stopLiveTv = vi.fn().mockResolvedValue(true);
    const view = render(<LiveTvPlayer runtime={runtime({ startLiveTv, stopLiveTv })} channel={channel} onClose={() => {}} {...props} />);
    await waitFor(() => expect(native.load).toHaveBeenCalledOnce());
    return { native, startLiveTv, stopLiveTv, view };
  }

  it("plays a channel in the native player, over the whole page", async () => {
    const { native, stopLiveTv, view } = await open();
    expect(native.load).toHaveBeenCalledWith(expect.stringContaining("/media/live-tv/s1/index.m3u8"), -1, -1);
    expect(native.play).toHaveBeenCalled();
    expect(managed.loadSource).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Volt News live playback" });
    expect(dialog.parentElement).toBe(document.body);
    expect(document.documentElement.dataset.liveVideo).toBe("true");
    await report({ type: "playing", positionMs: 24_000, live: true, seekStartMs: 10_000, seekEndMs: 30_000, paused: false });
    await report({ type: "timeupdate", positionMs: 24_000, live: true, seekStartMs: 10_000, seekEndMs: 30_000, paused: false });
    expect(screen.getByRole("slider", { name: "Live timeline" })).toHaveAttribute("min", "10");
    fireEvent.keyDown(dialog, { key: "ArrowLeft" });
    fireEvent.keyDown(screen.getByRole("slider"), { key: "ArrowLeft" });
    expect(native.seek).toHaveBeenLastCalledWith(14_000);
    fireEvent.click(screen.getByRole("button", { name: "Pause live channel" }));
    expect(native.pause).toHaveBeenCalled();
    view.unmount();
    await waitFor(() => expect(native.stop).toHaveBeenCalled());
    expect(stopLiveTv).toHaveBeenCalledWith("s1");
    expect(document.documentElement.dataset.liveVideo).toBeUndefined();
  });

  it("plays a recording from its beginning, and does not start it over by itself", async () => {
    const { native, startLiveTv } = await open({ recording: true, channel: { ...channel, id: "recording:7" } });
    expect(native.load).toHaveBeenCalledWith(expect.stringContaining("/s1/"), 0, -1);
    await report({ type: "playing", paused: false });
    await report({ type: "error", code: 2, paused: true });
    expect(screen.getByRole("alert")).toHaveTextContent("This recording stopped");
    expect(startLiveTv).toHaveBeenCalledOnce();
  });

  it("reconnects once by itself when a broadcast drops out", async () => {
    const { native, startLiveTv, stopLiveTv } = await open();
    await report({ type: "playing", paused: false });
    // AVPlayer reports itself paused once it has failed.
    await report({ type: "error", code: 2, paused: true });
    await waitFor(() => expect(native.load).toHaveBeenLastCalledWith(expect.stringContaining("/s2/"), -1, -1));
    expect(stopLiveTv).toHaveBeenCalledWith("s1");
    expect(screen.queryByRole("alert")).toBeNull();
    await report({ type: "playing", paused: false });
    await report({ type: "error", code: 2 });
    expect(screen.getByRole("alert")).toHaveTextContent("No signal");
    expect(startLiveTv).toHaveBeenCalledTimes(2);
  });

  it("tunes in again when Play follows a pause the server did not wait for", async () => {
    const { native, startLiveTv } = await open();
    await report({ type: "playing", paused: false });
    await report({ type: "pause", paused: true });
    await report({ type: "error", code: 2, paused: true });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(startLiveTv).toHaveBeenCalledOnce();
    // Play on the lock screen reaches the page as an event of the native player.
    await report({ type: "play", paused: false });
    await waitFor(() => expect(native.load).toHaveBeenLastCalledWith(expect.stringContaining("/s2/"), -1, -1));
    expect(startLiveTv).toHaveBeenCalledTimes(2);
  });
});
