import { msg, t } from "@volt/web-foundation";
import { useEffect, useState, useSyncExternalStore } from "react";
import { syncPlay, type SocketMessage } from "../sync-play";

// Playing on another screen: Volt apps signed in to the same account and the
// Chromecasts the server found. The server sends the list over /socket and takes
// commands at /api/volt/remote.

export type RemoteTrack = { index: number; label: string };

export type NowPlaying = {
  itemId: string;
  playableRef: string;
  title: string;
  subtitle: string | null;
  artworkUrl: string | null;
  positionMs: number;
  durationMs: number | null;
  paused: boolean;
  buffering: boolean;
  actionRequired: boolean;
  audioTracks: RemoteTrack[];
  subtitleTracks: RemoteTrack[];
  audioTrack: number | null;
  subtitleTrack: number | null;
  hasNext: boolean;
  hasPrevious: boolean;
};

export type RemoteTarget = {
  id: string;
  kind: "tv" | "chromecast" | "computer" | "phone";
  name: string;
  volume: number | null;
  muted: boolean;
  playing: NowPlaying | null;
  ageMs: number;
  connecting: boolean;
  busyWith: string | null;
  error: string | null;
  navigable: boolean;
};

export type RemoteKey = "up" | "down" | "left" | "right" | "select" | "back" | "home";

export type RemoteCommand =
  | { command: "play" | "pause" | "stop" | "next" | "previous" }
  | { command: "seek"; positionMs: number }
  | { command: "volume"; level: number }
  | { command: "mute"; muted: boolean }
  | { command: "audio"; index: number }
  | { command: "subtitle"; index: number | null }
  | { command: "press"; key: RemoteKey }
  | { command: "text"; text: string };

export type PlayRequest = {
  playableRef: string;
  /** Left out: where the viewer stopped last time. */
  positionMs?: number;
  audio?: number;
  /** −1: no subtitles. Left out: the screen's own setting. */
  subtitle?: number;
  autoplayNext?: boolean;
};

export type RemoteState = {
  /** null until the server has sent the list. */
  targets: RemoteTarget[] | null;
  receivedAt: number;
  /** The screen this app controls. Its name outlives a dropped connection. */
  connected: { id: string; name: string } | null;
  error: string | null;
};

const CONNECTED_KEY = "volt.player.remote.connected";
/** A TV app that reloads or loses Wi-Fi is back within this time. */
const MISSING_LIMIT_MS = 30_000;
const UNREACHABLE = msg("Can't reach the VOLT server. Check your connection and try again.");

function readConnected(): RemoteState["connected"] {
  try {
    const value = JSON.parse(window.sessionStorage.getItem(CONNECTED_KEY) ?? "null") as RemoteState["connected"];
    return value && typeof value.id === "string" && typeof value.name === "string" ? value : null;
  } catch { return null; }
}

function writeConnected(value: RemoteState["connected"]) {
  try {
    if (value) window.sessionStorage.setItem(CONNECTED_KEY, JSON.stringify(value));
    else window.sessionStorage.removeItem(CONNECTED_KEY);
  } catch { /* Private browsing: the connection lasts until the page closes. */ }
}

export class RemoteClient {
  private state: RemoteState = { targets: null, receivedAt: 0, connected: readConnected(), error: null };
  private listeners = new Set<() => void>();
  private watchers = 0;
  private missingTimer: number | undefined;

  constructor() {
    syncPlay.onOpen(() => { if (this.watchers > 0) this.subscribeToTargets(); });
    syncPlay.onMessage(message => this.receive(message));
  }

  snapshot = () => this.state;
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };

  private set(next: Partial<RemoteState>) {
    this.state = { ...this.state, ...next };
    this.listeners.forEach(listener => listener());
  }

  private subscribeToTargets() { syncPlay.send({ MessageType: "VoltRemoteWatch" }); }

  /** Keeps the list of screens current until the returned function is called. */
  watch() {
    this.watchers += 1;
    if (this.watchers === 1) this.subscribeToTargets();
    return () => {
      this.watchers -= 1;
      if (this.watchers === 0) {
        syncPlay.send({ MessageType: "VoltRemoteUnwatch" });
        this.set({ targets: null });
      }
    };
  }

  private receive(message: SocketMessage) {
    if (message.MessageType !== "VoltRemoteTargets") return;
    const targets = (message.Data?.targets ?? []) as RemoteTarget[];
    const { connected } = this.state;
    const found = connected && targets.find(target => target.id === connected.id);
    if (found || !connected) {
      window.clearTimeout(this.missingTimer);
      this.missingTimer = undefined;
    } else {
      this.missingTimer ??= window.setTimeout(() => this.disconnect(t("{device} isn't connected any more.", { device: connected.name })), MISSING_LIMIT_MS);
    }
    this.set({ targets, receivedAt: Date.now() });
  }

  connect(target: Pick<RemoteTarget, "id" | "name">) {
    const connected = { id: target.id, name: target.name };
    writeConnected(connected);
    this.set({ connected, error: null });
  }

  /** Stops controlling the screen; what it plays goes on. */
  disconnect(error: string | null = null) {
    window.clearTimeout(this.missingTimer);
    this.missingTimer = undefined;
    writeConnected(null);
    this.set({ connected: null, error });
  }

  clearError() { if (this.state.error) this.set({ error: null }); }

  private async post(path: string, body: unknown) {
    let response: Response;
    try {
      response = await fetch(`/api/volt/remote/targets/${path}`, {
        method: "POST",
        credentials: "same-origin",
        headers: { authorization: `Bearer ${syncPlay.accessToken() ?? ""}`, "content-type": "application/json" },
        body: JSON.stringify(body),
      });
    } catch { throw new Error(t(UNREACHABLE)); }
    if (response.ok) return;
    const answer = await response.json().catch(() => null) as { error?: string } | null;
    throw new Error(answer?.error ?? t("That didn't work. Try again."));
  }

  play(targetId: string, request: PlayRequest) {
    return this.post(`${encodeURIComponent(targetId)}/play`, request);
  }

  /** Failures end up in `state.error`: a remote has nowhere else to show them. */
  async command(command: RemoteCommand) {
    const target = this.state.connected;
    if (!target) return;
    this.predict(command);
    try {
      await this.post(`${encodeURIComponent(target.id)}/command`, command);
      this.clearError();
    } catch (error) {
      this.set({ error: error instanceof Error ? error.message : String(error) });
    }
  }

  /** Shows the expected result at once; the screen's own report follows. */
  private predict(command: RemoteCommand) {
    const { targets, connected, receivedAt } = this.state;
    const target = targets?.find(item => item.id === connected?.id);
    if (!targets || !target) return;
    const now = Date.now();
    const playing = target.playing && { ...target.playing, positionMs: livePositionMs(target, receivedAt, now) };
    let changed: RemoteTarget;
    switch (command.command) {
      case "play": case "pause":
        if (!playing) return;
        changed = { ...target, ageMs: 0, playing: { ...playing, paused: command.command === "pause" } }; break;
      case "seek":
        if (!playing) return;
        changed = { ...target, ageMs: 0, playing: { ...playing, positionMs: command.positionMs } }; break;
      case "volume": changed = { ...target, ageMs: 0, playing, volume: command.level, muted: false }; break;
      case "mute": changed = { ...target, ageMs: 0, playing, muted: command.muted }; break;
      default: return;
    }
    // The other targets keep their own age.
    this.set({
      receivedAt: now,
      targets: targets.map(item => item.id === changed.id ? changed : { ...item, ageMs: item.ageMs + now - receivedAt }),
    });
  }

  /** Test hook. */
  reset() {
    window.clearTimeout(this.missingTimer);
    this.missingTimer = undefined;
    writeConnected(null);
    this.watchers = 0;
    this.set({ targets: null, receivedAt: 0, connected: null, error: null });
  }
}

export const remote = new RemoteClient();

export function useRemoteState(): RemoteState {
  return useSyncExternalStore(remote.subscribe, remote.snapshot, remote.snapshot);
}

export function useConnectedTarget(): RemoteTarget | null {
  const { targets, connected } = useRemoteState();
  return targets?.find(target => target.id === connected?.id) ?? null;
}

export function livePositionMs(target: RemoteTarget, receivedAt: number, now = Date.now()): number {
  const { playing } = target;
  if (!playing) return 0;
  const moving = !playing.paused && !playing.buffering && !playing.actionRequired;
  const position = playing.positionMs + (moving ? target.ageMs + Math.max(0, now - receivedAt) : 0);
  return Math.min(position, playing.durationMs ?? Number.POSITIVE_INFINITY);
}

/** The position of what `target` plays, counted forward every half second. */
export function useLivePosition(target: RemoteTarget | null): number {
  const { receivedAt } = useRemoteState();
  const [, tick] = useState(0);
  const moving = Boolean(target?.playing && !target.playing.paused);
  useEffect(() => {
    if (!moving) return;
    const timer = window.setInterval(() => tick(value => value + 1), 500);
    return () => window.clearInterval(timer);
  }, [moving]);
  return target ? livePositionMs(target, receivedAt) : 0;
}

let languageNames: Intl.DisplayNames | null | undefined;

/** The server labels an untitled track with its language code: "eng · 5.1". */
export function remoteTrackLabel(label: string): string {
  const code = /^[a-z]{2,3}(?= · |$)/i.exec(label)?.[0];
  if (!code) return label;
  try {
    languageNames ??= new Intl.DisplayNames(undefined, { type: "language", fallback: "none" });
    return (languageNames.of(code) ?? code.toUpperCase()) + label.slice(code.length);
  } catch { return label; }
}
