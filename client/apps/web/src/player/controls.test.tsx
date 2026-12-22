import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlaybackAudioTrackOption, PlaybackSubtitleTrackOption } from "@volt/web-foundation";
import type { PlaybackControllerSnapshot, PlayerPlayable, VoltRuntimeLike } from "../runtime/module";
import { tapZone, useVideoGestures } from "./gestures";
import { audioLabel, formatOffset, languageKey, plainPlaybackError, subtitleLabel } from "./labels";
import { useMediaSession } from "./media-session";
import { TracksPanel } from "./panels";
import { DEFAULT_PREFERENCES, resetPlayerPreferences } from "./preferences";
import { PlayerPreferencesSettings } from "./settings-section";
import { SubtitleLayer, pictureBox } from "./subtitles";
import { useSleepTimer, type SleepTimer } from "./surface-hooks";

const audio = (over: Partial<PlaybackAudioTrackOption>) => ({ streamIndex: 1, isDefault: false, ...over }) as PlaybackAudioTrackOption;
const subtitle = (over: Partial<PlaybackSubtitleTrackOption>) => ({
  streamIndex: 3, language: "eng", title: null, status: "READY", requiresTranscode: false, isForced: false, isSdh: false, ...over,
}) as PlaybackSubtitleTrackOption;

afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

describe("track names", () => {
  it("treats every spelling of a language as one", () => {
    expect(["eng", "en", "en-US"].map(languageKey)).toEqual(["en", "en", "en"]);
    expect([null, "", "und", "??"].map(languageKey)).toEqual([null, null, null, null]);
  });

  it("puts the language first and says what is special", () => {
    expect(audioLabel(audio({ language: "fre", channels: 6, codec: "ac3", title: "Commentary" }), 0))
      .toEqual({ name: "French", detail: "Commentary · 5.1 surround · AC3" });
    expect(audioLabel(audio({}), 1).name).toBe("Track 2");
    expect(subtitleLabel(subtitle({ isForced: true }), 0)).toEqual({ name: "English", detail: "Foreign dialogue only" });
    expect(subtitleLabel(subtitle({ status: "PENDING" }), 0).detail).toBe("");
    expect(subtitleLabel(subtitle({ status: "UNAVAILABLE" }), 0).detail).toBe("Unavailable");
  });

  it("explains timing and failures in plain words", () => {
    expect([0, 500, -1_200].map(formatOffset)).toEqual(["In sync", "0.5 s later", "1.2 s earlier"]);
    expect(plainPlaybackError("Failed to fetch")).toContain("connection");
    expect(plainPlaybackError("no playable media source is available for this item")).toContain("isn't on your server right now");
    expect(plainPlaybackError("GraphQL response did not include playableForWatch")).toBe("This title isn't in your library.");
    expect(plainPlaybackError("The server is already streaming as many videos as it can. Try again in a minute.")).toContain("as many videos as it can");
    expect(plainPlaybackError("0x80004005")).toBe("Something went wrong during playback.");
  });
});

describe("audio and subtitles panel", () => {
  const panel = (over: Partial<Parameters<typeof TracksPanel>[0]> = {}) => {
    const props = {
      audioTracks: [audio({ language: "eng", isDefault: true }), audio({ streamIndex: 2, language: "fre" })],
      subtitleTracks: [subtitle({ status: "PENDING" }), subtitle({ streamIndex: 4, language: "ger", status: "UNAVAILABLE" })],
      selectedAudio: null, selectedSubtitle: null, preferences: DEFAULT_PREFERENCES, offsetMs: 0,
      onAudio: vi.fn(), onSubtitle: vi.fn(), onPreferences: vi.fn(), onOffset: vi.fn(), onClose: vi.fn(), ...over,
    };
    render(<TracksPanel {...props} />);
    return props;
  };

  it("marks what is playing and offers subtitles that still have to be extracted", async () => {
    const props = panel();
    const user = userEvent.setup();
    expect(screen.getAllByRole("radio", { checked: true }).map(item => item.textContent)).toEqual(["English", "Off"]);
    expect(screen.getByRole("radio", { name: /German/ })).toBeDisabled();
    await user.click(screen.getAllByRole("radio", { name: "English" })[1]);
    expect(props.onSubtitle).toHaveBeenCalledWith(props.subtitleTracks[0]);
    await user.click(screen.getByRole("radio", { name: "French" }));
    expect(props.onAudio).toHaveBeenCalledWith(props.audioTracks[1]);
  });

  it("goes back one page at a time, then closes", async () => {
    const props = panel({ selectedSubtitle: 3, offsetMs: 500 });
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Look and timing/ }));
    await user.click(screen.getByRole("button", { name: "Show subtitles a tenth of a second later" }));
    expect(props.onOffset).toHaveBeenCalledWith(600);
    await user.click(screen.getByRole("radio", { name: "Large" }));
    expect(props.onPreferences).toHaveBeenCalledWith({ subtitleSize: "large" });
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Audio and subtitles" })).toBeInTheDocument();
    expect(props.onClose).not.toHaveBeenCalled();
    await user.keyboard("{Escape}");
    expect(props.onClose).toHaveBeenCalledOnce();
  });
});

describe("subtitle layer", () => {
  const vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\nHello";
  const layer = (video: HTMLVideoElement, props: Partial<Parameters<typeof SubtitleLayer>[0]> = {}) =>
    <SubtitleLayer video={video} url="/subs.vtt" offsetMs={0} preferences={DEFAULT_PREFERENCES} controlsVisible={false} {...props} />;

  it("fits the picture inside black bars, or fills the screen", () => {
    expect(pictureBox(1000, 1000, 1600, 800, false)).toMatchObject({ width: 1000, height: 500, top: 250, left: 0 });
    expect(pictureBox(1000, 1000, 1600, 800, true)).toMatchObject({ width: 1000, height: 1000, top: 0, left: 0 });
  });

  it("waits while the server extracts a track, then shows it on time", async () => {
    vi.useFakeTimers();
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      fetch.mock.calls.length < 4 ? new Response(null, { status: 503 }) : new Response(vtt, { status: 200 }));
    const video = document.createElement("video");
    video.currentTime = 1.5;
    const onPreparing = vi.fn(), onError = vi.fn();
    const { rerender } = render(layer(video, { onPreparing, onError }));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(onPreparing).toHaveBeenCalledOnce();
    expect(onError).not.toHaveBeenCalled();
    expect(screen.getByText("Hello")).toBeInTheDocument();
    rerender(layer(video, { offsetMs: 1_000 }));
    expect(screen.queryByText("Hello")).not.toBeInTheDocument();
  });

  it("asks again when the connection breaks halfway, and says that the first answer was late", async () => {
    vi.useFakeTimers();
    const broken = new Response("WEBVTT");
    vi.spyOn(broken, "text").mockRejectedValue(new TypeError("network error"));
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(broken).mockResolvedValue(new Response(vtt));
    const video = document.createElement("video");
    video.currentTime = 1.5;
    const onError = vi.fn(), onReadyAfterWait = vi.fn(), onPreparing = vi.fn();
    render(layer(video, { onError, onReadyAfterWait, onPreparing }));
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(screen.getByText("Hello")).toBeInTheDocument();
    expect(onReadyAfterWait).toHaveBeenCalledExactlyOnceWith("/subs.vtt");
    expect(onError).not.toHaveBeenCalled();
    expect(onPreparing).not.toHaveBeenCalled();
  });

  it("shows nothing about one short wait, as for a file beside the video", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(new Response(null, { status: 503 })).mockResolvedValue(new Response(vtt));
    const quiet = [vi.spyOn(console, "error"), vi.spyOn(console, "warn")];
    const onError = vi.fn(), onPreparing = vi.fn();
    const video = document.createElement("video");
    video.currentTime = 1.5;
    render(layer(video, { onError, onPreparing }));
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    expect(screen.getByText("Hello")).toBeInTheDocument();
    for (const call of [onError, onPreparing, ...quiet]) expect(call).not.toHaveBeenCalled();
  });

  it("says so once when a track cannot be loaded", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 404 }));
    const onError = vi.fn();
    render(layer(document.createElement("video"), { onError }));
    await waitFor(() => expect(onError).toHaveBeenCalledOnce());
    expect(fetch).toHaveBeenCalledOnce();
  });
});

describe("touch and pointer on the picture", () => {
  const calls = { onToggle: vi.fn(), onFullscreen: vi.fn(), onShow: vi.fn(), onHide: vi.fn(), onSkip: vi.fn() };
  function Picture({ visible }: { visible: boolean }) {
    return <div data-testid="picture" {...useVideoGestures({ chromeVisible: visible, ...calls })} />;
  }
  const tap = (x: number) => {
    const picture = screen.getByTestId("picture");
    picture.getBoundingClientRect = () => ({ left: 0, top: 0, width: 300, height: 200 }) as DOMRect;
    for (const type of ["pointerdown", "pointerup"]) {
      const event = new MouseEvent(type, { bubbles: true, clientX: x });
      Object.defineProperties(event, { pointerType: { value: "touch" }, timeStamp: { value: Date.now() } });
      fireEvent(picture, event);
    }
  };
  beforeEach(() => { vi.useFakeTimers(); Object.values(calls).forEach(call => call.mockClear()); });

  it("divides the picture into back, middle and forward", () => {
    expect([10, 150, 290].map(x => tapZone(x, 300))).toEqual(["back", "middle", "forward"]);
    expect(tapZone(10, 0)).toBe("middle");
  });

  it("shows or hides the controls on one tap, without pausing", () => {
    const { rerender } = render(<Picture visible={false} />);
    tap(150);
    expect(calls.onShow).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(1_000);
    rerender(<Picture visible />);
    tap(150); vi.advanceTimersByTime(1_000);
    expect(calls.onHide).toHaveBeenCalledOnce();
    expect(calls.onToggle).not.toHaveBeenCalled();
  });

  it("skips on every tap after the first at one side", () => {
    render(<Picture visible={false} />);
    for (let taps = 0; taps < 3; taps++) { tap(290); vi.advanceTimersByTime(100); }
    expect(calls.onSkip.mock.calls).toEqual([[1], [1]]);
    vi.advanceTimersByTime(1_000);
    tap(10); vi.advanceTimersByTime(100); tap(290);
    expect(calls.onSkip).toHaveBeenCalledTimes(2);
  });
});

describe("system media controls", () => {
  const handlers = new Map<string, MediaSessionActionHandler | null>();
  const session = { metadata: null as { title: string; artist: string } | null, playbackState: "none", setPositionState: vi.fn(),
    setActionHandler: (name: string, handler: MediaSessionActionHandler | null) => { handlers.set(name, handler); } };
  const episode = { itemKind: "EPISODE", title: "Station Eleven", displayTitle: "Wheel of Fire", subtitle: "Episode 1", library: { name: "Shows" } } as PlayerPlayable;
  const actions = { play: vi.fn(), pause: vi.fn(), stop: vi.fn(), seekBy: vi.fn(), seekTo: vi.fn(), next: vi.fn(), previous: null };
  const snapshot = { playback: {}, paused: false, playbackRate: 1, phase: "playing", logicalPositionMs: 5_000, logicalRuntimeMs: 60_000 } as unknown as PlaybackControllerSnapshot;

  beforeEach(() => {
    handlers.clear();
    vi.stubGlobal("MediaMetadata", class { constructor(details: object) { Object.assign(this, details); } });
    Object.defineProperty(navigator, "mediaSession", { value: session, configurable: true });
  });
  afterEach(() => { vi.unstubAllGlobals(); Reflect.deleteProperty(navigator, "mediaSession"); });

  it("describes what is playing, answers its buttons, and clears up afterwards", () => {
    const { rerender, unmount } = renderHook(({ controller }) =>
      useMediaSession({ playable: episode, controller, accessToken: null, actions }), { initialProps: { controller: snapshot } });
    expect(session.metadata).toMatchObject({ title: "Wheel of Fire", artist: "Station Eleven" });
    expect(session.setPositionState).toHaveBeenLastCalledWith({ duration: 60, position: 5, playbackRate: 1 });
    expect(handlers.get("nexttrack")).toBeTypeOf("function");
    expect(handlers.has("previoustrack")).toBe(false);
    handlers.get("seekbackward")!({ action: "seekbackward" });
    expect(actions.seekBy).toHaveBeenCalledWith(-10_000);
    handlers.get("seekto")!({ action: "seekto", seekTime: 30 });
    expect(actions.seekTo).toHaveBeenCalledWith(30_000);
    rerender({ controller: { ...snapshot, paused: true } });
    expect(session.playbackState).toBe("paused");
    unmount();
    expect(session).toMatchObject({ metadata: null, playbackState: "none" });
    expect(handlers.get("play")).toBeNull();
  });
});

describe("sleep timer and saved choices", () => {
  it("fires once when the time is up", () => {
    vi.useFakeTimers();
    const elapsed = vi.fn();
    const timer: SleepTimer = { minutes: 15, at: Date.now() + 15 * 60_000 };
    renderHook(() => useSleepTimer(timer, elapsed));
    vi.advanceTimersByTime(14 * 60_000);
    expect(elapsed).not.toHaveBeenCalled();
    vi.advanceTimersByTime(2 * 60_000);
    expect(elapsed).toHaveBeenCalledOnce();
  });

  it("offers the same choices on the settings page", async () => {
    localStorage.clear(); resetPlayerPreferences();
    const runtime = { authSnapshot: () => ({ access_token: null, viewer: null }) } as unknown as VoltRuntimeLike;
    const user = userEvent.setup();
    render(<PlayerPreferencesSettings runtime={runtime} />);
    await user.selectOptions(screen.getByLabelText("Show subtitles"), "foreign");
    await user.selectOptions(screen.getByLabelText("Audio language"), "ja");
    await user.click(screen.getByRole("switch", { name: "Skip intros automatically" }));
    expect(screen.getByLabelText("Audio language")).toHaveDisplayValue("Japanese");
    expect(JSON.parse(localStorage.getItem("volt.playerPreferences/signed-out")!))
      .toMatchObject({ subtitleMode: "foreign", audioLanguage: "ja", skipIntros: "always" });
  });
});
