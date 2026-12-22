import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { syncPlay } from "../sync-play";
import { CastButton } from "./device-picker";
import { livePositionMs, remote, remoteTrackLabel, type NowPlaying, type RemoteTarget } from "./remote-client";
import { RemoteBar, RemoteGate, RemotePage } from "./remote-control";
import { RemoteReceiver, useRemotePlayer } from "./remote-receiver";
import type { PlaybackControllerSnapshot, PlayerPlayable, VoltRuntimeLike } from "../runtime/module";

const film: NowPlaying = {
  itemId: "i1", playableRef: "movie:i1", title: "Night Train", subtitle: null, artworkUrl: null, positionMs: 60_000, durationMs: 180_000,
  paused: true, buffering: false, actionRequired: false, audioTracks: [{ index: 1, label: "eng" }, { index: 2, label: "fra" }],
  subtitleTracks: [{ index: 3, label: "eng" }], audioTrack: 1, subtitleTrack: null, hasNext: false, hasPrevious: false,
};
const tv = (change: Partial<RemoteTarget> = {}): RemoteTarget => ({
  id: "app-1", kind: "tv", name: "VOLT on TV", volume: 0.5, muted: false, playing: null, ageMs: 0,
  connecting: false, busyWith: null, error: null, navigable: true, ...change,
});
const targets = (...list: RemoteTarget[]) => act(() => syncPlay.receive({ MessageType: "VoltRemoteTargets", Data: { targets: list } }));
const answer = vi.fn<typeof fetch>();
const sent = () => answer.mock.calls.map(([url, init]) => [String(url).replace("/api/volt/remote/targets/", ""), JSON.parse(String(init?.body))]);
const Where = () => { const location = useLocation(); return <output>{location.pathname}</output>; };

beforeEach(() => {
  answer.mockReset().mockImplementation(async () => new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", answer);
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
});
afterEach(() => { cleanup(); act(() => { remote.reset(); syncPlay.reset(); }); vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe("choosing a screen", () => {
  it("connects from the browse pages without starting anything", () => {
    render(<CastButton />);
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    expect(screen.getByText("Looking for screens…")).toBeInTheDocument();
    targets();
    expect(screen.getByText("No screens found.")).toBeInTheDocument();
    targets(tv(), tv({ id: "cast-1", kind: "chromecast", name: "Bedroom", busyWith: "Another app" }));
    expect(screen.getByRole("button", { name: /Bedroom/ })).toHaveTextContent("In use: Another app");
    fireEvent.click(screen.getByRole("button", { name: /VOLT on TV/ }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Playing on VOLT on TV" })).toBeInTheDocument();
    expect(answer).not.toHaveBeenCalled();
  });

  it("keeps the list open with the reason when the player can't hand over", async () => {
    const onPick = vi.fn(async () => { throw new Error("Bedroom didn't answer."); });
    render(<CastButton onPick={onPick} />);
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    targets(tv());
    fireEvent.click(screen.getByRole("button", { name: /VOLT on TV/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Bedroom didn't answer.");
    expect(remote.snapshot().connected).toBeNull();
  });

  it("offers AirPlay when Safari sees a receiver", () => {
    const show = vi.fn();
    render(<CastButton airPlay={{ available: true, active: false, show }} />);
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    fireEvent.click(screen.getByRole("button", { name: /AirPlay/ }));
    expect(show).toHaveBeenCalledOnce();
  });
});

describe("remote control", () => {
  const page = () => render(<MemoryRouter><RemotePage /></MemoryRouter>);

  it("sends each control and shows the expected result at once", async () => {
    remote.connect(tv());
    page();
    targets(tv({ playing: film }));
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(screen.getByRole("button", { name: "Pause" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    fireEvent.change(screen.getByLabelText("Subtitles"), { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText("Subtitles"), { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("Audio"), { target: { value: "2" } });
    fireEvent.click(screen.getByRole("button", { name: "Mute" }));
    fireEvent.click(screen.getByRole("button", { name: "OK" }));
    fireEvent.change(screen.getByLabelText("Type on the TV"), { target: { value: "harbor" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop playing" }));
    await waitFor(() => expect(answer).toHaveBeenCalledTimes(9));
    expect(sent().map(([, body]) => body)).toEqual([
      { command: "play" }, { command: "pause" }, { command: "subtitle", index: 3 }, { command: "subtitle", index: null }, { command: "audio", index: 2 },
      { command: "mute", muted: true }, { command: "press", key: "select" }, { command: "text", text: "harbor" }, { command: "stop" },
    ]);
    expect(sent()[0][0]).toBe("app-1/command");
  });

  it("seeks once, when the slider is released", async () => {
    remote.connect(tv());
    page();
    targets(tv({ playing: film }));
    const slider = screen.getByLabelText("Position");
    fireEvent.input(slider, { target: { value: "90000" } });
    fireEvent.input(slider, { target: { value: "120000" } });
    expect(screen.getByText("2:00")).toBeInTheDocument();
    expect(answer).not.toHaveBeenCalled();
    slider.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => expect(sent()).toEqual([["app-1/command", { command: "seek", positionMs: 120_000 }]]));
  });

  it("has no arrows for a Chromecast, and shows why a command failed", async () => {
    answer.mockImplementation(async () => Response.json({ error: "This screen isn't connected any more." }, { status: 404 }));
    const cast = tv({ id: "cast-1", kind: "chromecast", name: "Bedroom", navigable: false, playing: film });
    remote.connect(cast);
    page();
    targets(cast);
    expect(screen.queryByRole("button", { name: "OK" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("isn't connected any more");
  });

  it("gives a missing screen half a minute before letting go of it", () => {
    vi.useFakeTimers();
    remote.connect(tv());
    render(<MemoryRouter><RemoteBar /></MemoryRouter>);
    targets();
    act(() => { vi.advanceTimersByTime(20_000); });
    expect(screen.getByText("Reconnecting…")).toBeInTheDocument();
    targets(tv());
    act(() => { vi.advanceTimersByTime(40_000); });
    expect(remote.snapshot().connected?.id).toBe("app-1");
    targets();
    act(() => { vi.advanceTimersByTime(31_000); });
    expect(screen.getByRole("alert")).toHaveTextContent("VOLT on TV isn't connected any more.");
  });

  it("counts the position forward only while the film moves", () => {
    const now = 1_000_000;
    expect(livePositionMs(tv({ ageMs: 500, playing: { ...film, paused: false } }), now - 2_000, now)).toBe(62_500);
    expect(livePositionMs(tv({ ageMs: 500, playing: film }), now - 2_000, now)).toBe(60_000);
    expect(livePositionMs(tv({ playing: { ...film, paused: false } }), now - 900_000, now)).toBe(180_000);
  });

  it("names a track by its language", () => {
    expect(remoteTrackLabel("eng · 5.1")).toBe("English · 5.1");
    expect(remoteTrackLabel("Commentary")).toBe("Commentary");
  });
});

describe("playing while connected", () => {
  const visit = (state?: object) => render(<MemoryRouter initialEntries={[{ pathname: "/player/watch/movie:i1", state }]}><Where /><Routes>
    <Route path="/player/watch/:ref" element={<RemoteGate playableRef="movie:i1"><p>Local player</p></RemoteGate>} />
    <Route path="*" element={null} />
  </Routes></MemoryRouter>);

  it("plays here when nothing is connected", () => {
    visit();
    expect(screen.getByText("Local player")).toBeInTheDocument();
  });

  it("starts the title on the connected screen and opens the remote", async () => {
    remote.connect(tv());
    visit({ startMode: "beginning" });
    expect(screen.queryByText("Local player")).toBeNull();
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("/player/remote"));
    expect(sent()).toEqual([["app-1/play", { playableRef: "movie:i1", positionMs: 0 }]]);
  });

  it("offers to play here when the screen can't", async () => {
    answer.mockImplementation(async () => Response.json({ error: "Another person is using this TV." }, { status: 409 }));
    remote.connect(tv());
    visit();
    expect(await screen.findByRole("alert")).toHaveTextContent("Another person is using this TV.");
    fireEvent.click(screen.getByRole("button", { name: "Play here" }));
    expect(screen.getByText("Local player")).toBeInTheDocument();
    expect(remote.snapshot().connected).toBeNull();
  });

  it("never passes on a title that another device started here", () => {
    remote.connect(tv());
    visit({ remoteLaunch: { positionMs: null, audio: null, subtitle: null } });
    expect(screen.getByText("Local player")).toBeInTheDocument();
  });
});

describe("being controlled", () => {
  const say = (MessageType: string, Data: Record<string, unknown>) => act(() => syncPlay.receive({ MessageType, Data }));

  it("opens the title, shows messages and types into the search field", () => {
    const changed = vi.fn();
    render(<MemoryRouter initialEntries={["/player"]}><RemoteReceiver signedIn /><Where /><input type="search" value="" onChange={event => changed(event.currentTarget.value)} /></MemoryRouter>);
    say("GeneralCommand", { Name: "SendString", Arguments: { String: "harbor" } });
    expect(changed).toHaveBeenCalledWith("harbor");
    say("GeneralCommand", { Name: "DisplayMessage", Arguments: { Header: "Sam", Text: "Dinner is ready" } });
    expect(screen.getByRole("alert")).toHaveTextContent("Dinner is ready");
    say("Play", { ItemIds: ["i1"], PlayCommand: "PlayNow", VoltPlayableRef: "movie:i1" });
    expect(screen.getByRole("status")).toHaveTextContent(/watch\/movie/);
    say("GeneralCommand", { Name: "GoHome", Arguments: {} });
    expect(screen.getByRole("status")).toHaveTextContent(/^\/player/);
  });

  it("reports what it plays and carries out commands", async () => {
    const send = vi.spyOn(syncPlay, "send");
    const video = document.createElement("video");
    const controller = {
      phase: "playing", paused: false, playbackActionRequired: false, logicalPositionMs: 30_000, logicalRuntimeMs: 180_000,
      selectedAudioTrackIndex: 1, selectedSubtitleTrackIndex: null,
      playback: { audioTracks: [], subtitleTracks: [{ streamIndex: 3, status: "READY", language: "eng", title: null }, { streamIndex: 4, status: "PENDING", title: null }] },
    } as unknown as PlaybackControllerSnapshot;
    const runtime = {
      togglePause: vi.fn(), seekTo: vi.fn(async () => {}), setAudioTrack: vi.fn(async () => {}), setSubtitleTrack: vi.fn(async () => {}),
      playbackControllerSnapshot: () => controller,
    };
    const playable = { itemId: "i1", playableRef: "movie:i1", title: "Night Train", itemKind: "MOVIE", nextPlayableRef: null, previousPlayableRef: null } as unknown as PlayerPlayable;
    const onExit = vi.fn(), start = vi.fn(), onNext = vi.fn();
    const Player = () => { useRemotePlayer({ playable, controller, runtime: runtime as unknown as VoltRuntimeLike, video, start, onNext, onExit }); return null; };
    const launch = { remoteLaunch: { positionMs: 90_000, audio: 2, subtitle: 3 } };
    const view = render(<MemoryRouter initialEntries={[{ pathname: "/", state: launch }]}><RemoteReceiver signedIn /><Player /></MemoryRouter>);

    const report = () => (send.mock.calls.filter(([message]) => message.MessageType === "VoltPlayerState").at(-1)![0].Data as { playing?: NowPlaying; volume?: number | null });
    expect(report().playing).toMatchObject({ playableRef: "movie:i1", positionMs: 30_000, subtitleTracks: [{ index: 3, label: "ENG" }] });
    // The other device's position and tracks are taken over, once.
    await waitFor(() => expect(runtime.seekTo).toHaveBeenCalledExactlyOnceWith(90_000));
    expect(runtime.setAudioTrack).toHaveBeenCalledExactlyOnceWith(2);
    expect(runtime.setSubtitleTrack).toHaveBeenCalledExactlyOnceWith(3);

    say("Playstate", { Command: "Pause" });
    expect(runtime.togglePause).toHaveBeenCalledOnce();
    say("Playstate", { Command: "Unpause" });
    expect(start).not.toHaveBeenCalled();
    say("Playstate", { Command: "Seek", SeekPositionTicks: 1_200_000_000 });
    expect(runtime.seekTo).toHaveBeenLastCalledWith(120_000);
    say("Playstate", { Command: "NextTrack" });
    expect(onNext).not.toHaveBeenCalled();
    say("GeneralCommand", { Name: "SetVolume", Arguments: { Volume: "30" } });
    expect(video.volume).toBeCloseTo(0.3);
    say("GeneralCommand", { Name: "SetSubtitleStreamIndex", Arguments: { Index: "-1" } });
    expect(runtime.setSubtitleTrack).toHaveBeenLastCalledWith(null);
    say("Playstate", { Command: "Stop" });
    expect(onExit).toHaveBeenCalledOnce();

    expect(report()).toMatchObject({ volume: 0.3 });
    video.dataset.nativeVideo = "true";
    view.rerender(<MemoryRouter><RemoteReceiver signedIn /><Player key="native" /></MemoryRouter>);
    expect(report()).toMatchObject({ volume: null });

    view.rerender(<MemoryRouter><RemoteReceiver signedIn /></MemoryRouter>);
    expect(report().playing).toBeUndefined();
  });
});
