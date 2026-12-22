import { afterEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { syncPlay, useSyncPlayFollower } from "./sync-play";

afterEach(() => syncPlay.reset());

describe("syncPlay client", () => {
  it("tracks the group, members and queue from socket updates", () => {
    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "GroupJoined", Data: { GroupId: "g", GroupName: "Movie night", Participants: ["Ann"], State: "Idle" } } });
    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "UserJoined", Data: "Bo" } });
    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "PlayQueue", Data: {
      Playlist: [{ ItemId: "i1", PlaylistItemId: "p1", VoltPlayableRef: "movie:i1" }], PlayingItemIndex: 0,
    } } });
    const state = syncPlay.snapshot();
    expect(state.groupName).toBe("Movie night");
    expect(state.participants).toEqual(["Ann", "Bo"]);
    expect(state.queue[0]).toEqual({ itemId: "i1", playlistItemId: "p1", playableRef: "movie:i1" });
    expect(state.queueRevision).toBe(1);

    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "GroupLeft", Data: "g" } });
    expect(syncPlay.snapshot().groupId).toBeNull();
  });

  it("converts commands to local time and milliseconds", () => {
    const listener = vi.fn();
    const off = syncPlay.onCommand(listener);
    const now = Date.now();
    syncPlay.receive({ MessageType: "SyncPlayCommand", Data: {
      Command: "Unpause", PositionTicks: 600_000_000, PlaylistItemId: "p1",
      EmittedAt: new Date(now).toISOString(), When: new Date(now + 750).toISOString(),
    } });
    off();
    const command = listener.mock.calls[0][0];
    expect(command.command).toBe("Unpause");
    expect(command.positionMs).toBe(60_000);
    expect(Math.abs(command.whenLocalMs - (Date.now() + 750))).toBeLessThan(100);
  });
});

describe("following a group", () => {
  const queue = (startMs: number) => {
    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "GroupJoined", Data: { GroupId: "g", GroupName: "Movie night", Participants: ["Ann"], State: "Playing" } } });
    syncPlay.receive({ MessageType: "SyncPlayGroupUpdate", Data: { GroupId: "g", Type: "PlayQueue", Data: {
      Reason: "NewPlaylist", Playlist: [{ ItemId: "i1", PlaylistItemId: "p1" }], PlayingItemIndex: 0, StartPositionTicks: startMs * 10_000,
    } } });
  };
  const player = (currentTime: number) => {
    const video = document.createElement("video");
    Object.defineProperty(video, "readyState", { value: 4 });
    Object.defineProperty(video, "buffered", { value: { length: 0 } });
    video.pause = vi.fn();
    video.play = vi.fn().mockResolvedValue(undefined);
    video.currentTime = currentTime;
    return video;
  };
  const follow = (video: HTMLVideoElement, seekTo: (ms: number) => void) => renderHook(() => useSyncPlayFollower({
    itemId: "i1", video, seekTo, originMs: 60_000, streamId: "s", requestedMs: 60_000,
  }));

  it("counts from where a resumed stream starts, not from its own clock", () => {
    vi.useFakeTimers();
    const ready = vi.spyOn(syncPlay, "ready").mockResolvedValue(new Response());
    const seekTo = vi.fn();
    queue(65_000);
    const { unmount } = follow(player(5), seekTo);
    vi.advanceTimersByTime(300);
    expect(seekTo).not.toHaveBeenCalled();
    expect(ready).toHaveBeenCalledWith(65_000, false);
    unmount();
    vi.useRealTimers();
  });

  it("goes to the group's position and only then says it is ready", () => {
    vi.useFakeTimers();
    const ready = vi.spyOn(syncPlay, "ready").mockResolvedValue(new Response());
    ready.mockClear();
    const video = player(5);
    const seekTo = vi.fn();
    queue(100_000);
    const { unmount } = follow(video, seekTo);
    vi.advanceTimersByTime(1_000);
    expect(seekTo).toHaveBeenCalledWith(100_000);
    expect(ready).not.toHaveBeenCalled();
    video.currentTime = 40;
    vi.advanceTimersByTime(300);
    expect(ready).toHaveBeenCalledWith(100_000, false);
    unmount();
    vi.useRealTimers();
  });

  it("does not pause everyone when this page closes", () => {
    vi.useFakeTimers();
    vi.spyOn(syncPlay, "ready").mockResolvedValue(new Response());
    const pause = vi.spyOn(syncPlay, "pause").mockResolvedValue(new Response());
    const video = player(5);
    queue(65_000);
    const { unmount } = follow(video, vi.fn());
    vi.advanceTimersByTime(5_000);
    window.dispatchEvent(new Event("pagehide"));
    video.dispatchEvent(new Event("pause"));
    expect(pause).not.toHaveBeenCalled();
    window.dispatchEvent(new Event("pageshow"));
    video.dispatchEvent(new Event("pause"));
    expect(pause).toHaveBeenCalledOnce();
    unmount();
    vi.useRealTimers();
  });
});
