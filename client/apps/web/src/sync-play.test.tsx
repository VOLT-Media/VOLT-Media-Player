import { afterEach, describe, expect, it, vi } from "vitest";
import { syncPlay } from "./sync-play";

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
