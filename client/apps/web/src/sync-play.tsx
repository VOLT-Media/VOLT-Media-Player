import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { playerWatchRoute } from "@volt/web-foundation";
import { browserClientDevice } from "./auth/session";

// "Watch together" over Volt's Jellyfin-compatible SyncPlay: REST requests to
// /SyncPlay/* and pushed updates on the /socket WebSocket. Jellyfin clients in
// the same group stay in sync with Volt web players.

const TICKS_PER_MS = 10_000;
/** Drift tolerated before a member re-seeks to the group position. */
const DRIFT_MS = 1_500;
/** Local media events this soon after applying a group command are echoes. */
const ECHO_WINDOW_MS = 1_200;

export type SyncPlayQueueItem = { itemId: string; playlistItemId: string; playableRef: string | null };
export type SyncPlayGroup = { GroupId: string; GroupName: string; State: string; Participants: string[] };
export type SyncPlayCommand = { command: "Pause" | "Unpause" | "Seek" | "Stop"; positionMs: number; whenLocalMs: number; playlistItemId: string };

export type SyncPlayState = {
  groupId: string | null;
  groupName: string | null;
  participants: string[];
  groupState: string;
  queue: SyncPlayQueueItem[];
  playingIndex: number;
  /** Bumped on each new queue so followers re-sync. */
  queueRevision: number;
  notice: string | null;
};

const EMPTY: SyncPlayState = { groupId: null, groupName: null, participants: [], groupState: "Idle", queue: [], playingIndex: -1, queueRevision: 0, notice: null };

export type SocketMessage = { MessageType?: string; Data?: Record<string, unknown> };
type Message = SocketMessage;

class SyncPlayClient {
  private state: SyncPlayState = EMPTY;
  private listeners = new Set<() => void>();
  private commandListeners = new Set<(command: SyncPlayCommand) => void>();
  private messageListeners = new Set<(message: SocketMessage) => void>();
  private openListeners = new Set<() => void>();
  private socket: WebSocket | null = null;
  private token: string | null = null;
  private reconnectTimer: number | undefined;
  /** Server clock minus local clock, from EmittedAt on commands. */
  private clockOffsetMs = 0;

  snapshot = () => this.state;
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  onCommand(listener: (command: SyncPlayCommand) => void) { this.commandListeners.add(listener); return () => { this.commandListeners.delete(listener); }; }

  // The socket also carries remote control; see ./remote.
  onMessage(listener: (message: SocketMessage) => void) { this.messageListeners.add(listener); return () => { this.messageListeners.delete(listener); }; }
  onOpen(listener: () => void) { this.openListeners.add(listener); return () => { this.openListeners.delete(listener); }; }
  /** Dropped while disconnected: `onOpen` listeners send the current state again. */
  send(message: SocketMessage) {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify(message));
  }
  accessToken = () => this.token;

  private set(next: Partial<SyncPlayState>) {
    this.state = { ...this.state, ...next };
    this.listeners.forEach(listener => listener());
  }

  connect(token: string | null) {
    if (token === this.token && this.socket && this.socket.readyState <= WebSocket.OPEN) return;
    this.disconnect();
    this.token = token;
    if (!token || typeof WebSocket === "undefined") return;
    const scheme = window.location.protocol === "https:" ? "wss" : "ws";
    const url = `${scheme}://${window.location.host}/socket?api_key=${encodeURIComponent(token)}&deviceId=${encodeURIComponent(browserClientDevice().clientDeviceId)}`;
    const socket = new WebSocket(url);
    this.socket = socket;
    let keepAlive: number | undefined;
    socket.onopen = () => this.openListeners.forEach(listener => listener());
    socket.onmessage = event => {
      let message: Message;
      try { message = JSON.parse(String(event.data)) as Message; } catch { return; }
      if (message.MessageType === "ForceKeepAlive") {
        const seconds = Number(message.Data ?? 60) || 60;
        window.clearInterval(keepAlive);
        keepAlive = window.setInterval(() => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify({ MessageType: "KeepAlive" })), seconds * 500);
      } else {
        this.receive(message);
      }
    };
    socket.onclose = () => {
      window.clearInterval(keepAlive);
      if (this.socket !== socket) return;
      this.socket = null;
      // Reconnect while the page is signed in; group membership is kept server-side.
      this.reconnectTimer = window.setTimeout(() => this.connect(this.token), 3_000);
    };
  }

  disconnect() {
    window.clearTimeout(this.reconnectTimer);
    const socket = this.socket;
    this.socket = null;
    socket?.close();
  }

  receive(message: Message) {
    const data = (message.Data ?? {}) as Record<string, unknown>;
    if (message.MessageType === "SyncPlayGroupUpdate") {
      const type = String(data.Type ?? "");
      const payload = data.Data as Record<string, unknown> | string | undefined;
      switch (type) {
        case "GroupJoined": {
          const info = payload as Record<string, unknown>;
          this.set({ groupId: String(info.GroupId), groupName: String(info.GroupName ?? ""), participants: (info.Participants as string[]) ?? [], groupState: String(info.State ?? "Idle"), notice: null });
          break;
        }
        case "UserJoined":
          this.set({ participants: [...this.state.participants, String(payload)], notice: `${String(payload)} joined` });
          break;
        case "UserLeft": {
          const name = String(payload);
          const index = this.state.participants.indexOf(name);
          this.set({ participants: this.state.participants.filter((_, i) => i !== index), notice: `${name} left` });
          break;
        }
        case "GroupLeft":
        case "NotInGroup":
          this.set({ ...EMPTY, queueRevision: this.state.queueRevision });
          break;
        case "GroupDoesNotExist":
          this.set({ notice: "That group has ended." });
          break;
        case "StateUpdate":
          this.set({ groupState: String((payload as Record<string, unknown>)?.State ?? this.state.groupState) });
          break;
        case "PlayQueue": {
          const queue = payload as Record<string, unknown>;
          const playlist = ((queue.Playlist as Array<Record<string, unknown>>) ?? []).map(item => ({
            itemId: String(item.ItemId), playlistItemId: String(item.PlaylistItemId),
            playableRef: typeof item.VoltPlayableRef === "string" ? item.VoltPlayableRef : null,
          }));
          this.set({ queue: playlist, playingIndex: Number(queue.PlayingItemIndex ?? -1), queueRevision: this.state.queueRevision + 1 });
          break;
        }
      }
    } else if (message.MessageType === "SyncPlayCommand") {
      const emittedAt = Date.parse(String(data.EmittedAt ?? ""));
      if (Number.isFinite(emittedAt)) this.clockOffsetMs = emittedAt - Date.now();
      const when = Date.parse(String(data.When ?? "")) - this.clockOffsetMs;
      const command: SyncPlayCommand = {
        command: String(data.Command) as SyncPlayCommand["command"],
        positionMs: Math.round(Number(data.PositionTicks ?? 0) / TICKS_PER_MS),
        whenLocalMs: Number.isFinite(when) ? when : Date.now(),
        playlistItemId: String(data.PlaylistItemId ?? ""),
      };
      this.commandListeners.forEach(listener => listener(command));
    } else {
      this.messageListeners.forEach(listener => listener(message));
    }
  }

  private async post(path: string, body: unknown = {}): Promise<Response> {
    if (!this.token) throw new Error("Sign in to watch together.");
    const response = await fetch(`/SyncPlay/${path}`, {
      method: "POST",
      credentials: "same-origin",
      headers: { authorization: `Bearer ${this.token}`, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!response.ok && response.status !== 204) throw new Error(path === "Join" ? "That group has ended." : "Watch together is unavailable right now.");
    return response;
  }

  async groups(): Promise<SyncPlayGroup[]> {
    if (!this.token) return [];
    const response = await fetch("/SyncPlay/List", { credentials: "same-origin", headers: { authorization: `Bearer ${this.token}` } });
    return response.ok ? (response.json() as Promise<SyncPlayGroup[]>) : [];
  }

  async create(name: string, itemId: string, positionMs: number) {
    await this.post("New", { GroupName: name });
    await this.post("SetNewQueue", { PlayingQueue: [itemId], PlayingItemPosition: 0, StartPositionTicks: Math.round(positionMs) * TICKS_PER_MS });
  }
  join(groupId: string) { return this.post("Join", { GroupId: groupId }); }
  leave() { return this.post("Leave"); }
  setQueue(itemId: string, positionMs: number) {
    return this.post("SetNewQueue", { PlayingQueue: [itemId], PlayingItemPosition: 0, StartPositionTicks: Math.round(positionMs) * TICKS_PER_MS });
  }
  pause() { return this.post("Pause"); }
  unpause() { return this.post("Unpause"); }
  seek(positionMs: number) { return this.post("Seek", { PositionTicks: Math.round(positionMs) * TICKS_PER_MS }); }
  ready(positionMs: number, isPlaying: boolean) {
    return this.post("Ready", { When: new Date(Date.now() + this.clockOffsetMs).toISOString(), PositionTicks: Math.round(positionMs) * TICKS_PER_MS, IsPlaying: isPlaying, PlaylistItemId: this.currentPlaylistItemId() });
  }
  buffering(positionMs: number, isPlaying: boolean) {
    return this.post("Buffering", { When: new Date(Date.now() + this.clockOffsetMs).toISOString(), PositionTicks: Math.round(positionMs) * TICKS_PER_MS, IsPlaying: isPlaying, PlaylistItemId: this.currentPlaylistItemId() });
  }
  currentPlaylistItemId(): string {
    return this.state.queue[this.state.playingIndex]?.playlistItemId ?? "";
  }
  /** Test hook. */
  reset() { this.disconnect(); this.token = null; this.state = EMPTY; this.listeners.forEach(listener => listener()); }
}

export const syncPlay = new SyncPlayClient();

export function useSyncPlayState(): SyncPlayState {
  return useSyncExternalStore(syncPlay.subscribe, syncPlay.snapshot, syncPlay.snapshot);
}

/** App level: keeps the socket open while signed in and follows the group's
 * queue to the right watch page. */
export function SyncPlayNavigator({ accessToken }: { accessToken: string | null }) {
  const navigate = useNavigate();
  const location = useLocation();
  const state = useSyncPlayState();
  useEffect(() => { syncPlay.connect(accessToken); }, [accessToken]);
  useEffect(() => () => syncPlay.disconnect(), []);
  useEffect(() => {
    if (!state.groupId) return;
    const ref = state.queue[state.playingIndex]?.playableRef;
    if (!ref) return;
    const target = playerWatchRoute(ref);
    if (decodeURIComponent(location.pathname) !== decodeURIComponent(target)) navigate(target);
    // Only on a new queue, not on every route change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.queueRevision, state.groupId]);
  return null;
}

/** Watch page: applies group commands to the video and reports this viewer's
 * play / pause / seek to the group. */
export function useSyncPlayFollower({ itemId, video, seekTo }: {
  itemId: string;
  video: HTMLVideoElement | null;
  seekTo: (positionMs: number) => Promise<unknown> | void;
}) {
  const state = useSyncPlayState();
  const echoUntil = useRef(0);
  const inGroupForItem = Boolean(state.groupId) && state.queue[state.playingIndex]?.itemId === itemId;

  // Group -> this player.
  useEffect(() => {
    if (!inGroupForItem || !video) return;
    const timers: number[] = [];
    const apply = (fn: () => void, windowMs = ECHO_WINDOW_MS) => { echoUntil.current = Date.now() + windowMs; fn(); };
    const off = syncPlay.onCommand(command => {
      const here = video.currentTime * 1000;
      if (command.command === "Pause" || command.command === "Stop") {
        apply(() => {
          video.pause();
          if (Math.abs(here - command.positionMs) > DRIFT_MS) void seekTo(command.positionMs);
        });
      } else if (command.command === "Seek") {
        // A seek outside the buffer reloads the stream: ignore its events longer.
        apply(() => { video.pause(); void seekTo(command.positionMs); }, 4_000);
        const done = () => { void syncPlay.ready(command.positionMs, false).catch(() => undefined); };
        video.addEventListener("seeked", done, { once: true });
        timers.push(window.setTimeout(done, 4_000));
      } else if (command.command === "Unpause") {
        const delay = Math.max(0, command.whenLocalMs - Date.now());
        timers.push(window.setTimeout(() => apply(() => {
          const target = command.positionMs + Math.max(0, Date.now() - command.whenLocalMs);
          if (Math.abs(video.currentTime * 1000 - target) > DRIFT_MS) void seekTo(target);
          void video.play().catch(() => undefined);
        }), delay));
      }
    });
    // Joined or switched item: tell the group this player can play.
    const announce = () => { void syncPlay.ready(video.currentTime * 1000, !video.paused).catch(() => undefined); };
    if (video.readyState >= 3) announce(); else video.addEventListener("canplay", announce, { once: true });
    return () => { off(); timers.forEach(timer => window.clearTimeout(timer)); video.removeEventListener("canplay", announce); };
  }, [inGroupForItem, video, seekTo, state.queueRevision]);

  // This player -> group.
  useEffect(() => {
    if (!inGroupForItem || !video) return;
    const own = () => Date.now() > echoUntil.current;
    const onPlay = () => { if (own()) void syncPlay.unpause().catch(() => undefined); };
    const onPause = () => { if (own() && !video.ended) void syncPlay.pause().catch(() => undefined); };
    const onSeeked = () => { if (own()) void syncPlay.seek(video.currentTime * 1000).catch(() => undefined); };
    const onWaiting = () => { if (own()) void syncPlay.buffering(video.currentTime * 1000, true).catch(() => undefined); };
    const onPlaying = () => { void syncPlay.ready(video.currentTime * 1000, true).catch(() => undefined); };
    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("seeked", onSeeked);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("playing", onPlaying);
    return () => {
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("seeked", onSeeked);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("playing", onPlaying);
    };
  }, [inGroupForItem, video]);

  return state;
}

/** Settings popover section: start, join or leave a watch party. */
export function WatchTogetherPanel({ itemId, positionMs, title }: { itemId: string; positionMs: number; title: string }) {
  const state = useSyncPlayState();
  const [groups, setGroups] = useState<SyncPlayGroup[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (body: () => Promise<unknown>) => {
    setBusy(true); setError(null);
    try { await body(); } catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); } finally { setBusy(false); }
  };
  const inGroup = Boolean(state.groupId);
  const playingHere = state.queue[state.playingIndex]?.itemId === itemId;
  return (
    <details className="watch-together" onToggle={event => { if ((event.currentTarget as HTMLDetailsElement).open && !inGroup) void syncPlay.groups().then(setGroups); }}>
      <summary>{inGroup ? `Watching together · ${state.participants.length}` : "Watch together"}</summary>
      {inGroup ? (
        <div className="watch-together-body">
          <p className="watch-settings-note"><strong>{state.groupName}</strong>: {state.participants.join(", ")}</p>
          {state.notice ? <p className="watch-settings-note" role="status">{state.notice}</p> : null}
          {!playingHere ? <button type="button" className="watch-control-button" disabled={busy} onClick={() => void run(() => syncPlay.setQueue(itemId, positionMs))}>Watch this with the group</button> : null}
          <button type="button" className="watch-control-button" disabled={busy} onClick={() => void run(() => syncPlay.leave())}>Leave group</button>
        </div>
      ) : (
        <div className="watch-together-body">
          <p className="watch-settings-note">Play, pause and seek stay in step for everyone in the group, on any Volt or Jellyfin app.</p>
          <button type="button" className="watch-control-button watch-control-button-primary" disabled={busy}
            onClick={() => void run(() => syncPlay.create(`Watching ${title}`, itemId, positionMs))}>Start a group</button>
          {groups && groups.length > 0 ? (
            <ul className="watch-together-groups" aria-label="Groups to join">
              {groups.map(group => (
                <li key={group.GroupId}>
                  <button type="button" disabled={busy} onClick={() => void run(() => syncPlay.join(group.GroupId))}>
                    Join {group.GroupName} <small>{group.Participants.join(", ")}</small>
                  </button>
                </li>
              ))}
            </ul>
          ) : groups ? <p className="watch-settings-note">No groups right now.</p> : null}
        </div>
      )}
      {error ? <p className="watch-settings-error" role="alert">{error}</p> : null}
    </details>
  );
}
