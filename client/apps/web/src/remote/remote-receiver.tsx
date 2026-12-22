import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import {
  PLAYER_HOME_ROUTE, PLAYER_SIGN_IN_ROUTE, audioTrackLabel, playerWatchRoute, subtitleTrackLabel, t,
} from "@volt/web-foundation";
import { browserClientDevice } from "../auth/session";
import { isTelevision } from "../device";
import { pressRemoteKey } from "../remote-input";
import type { PlaybackControllerSnapshot, PlayerPlayable, VoltRuntimeLike } from "../runtime/module";
import { syncPlay, type SocketMessage } from "../sync-play";
import type { NowPlaying } from "./remote-client";

// This app as a screen that others control: it tells the server what it is and what
// it plays, and carries out the commands that arrive. The messages are Jellyfin's,
// so Jellyfin's remote controls work too.

const TICKS_PER_MS = 10_000;
const REPORT_EVERY_MS = 10_000;
/** A difference this small is only the time a report takes. */
const POSITION_TOLERANCE_MS = 2_000;
const MESSAGE_MS = 8_000;

/** Navigation state of a title that another device started here. */
export type RemoteLaunch = { positionMs: number | null; audio: number | null; /** −1: off. null: this screen's own setting. */ subtitle: number | null };

type PlayerReport = { /** null: this player has no volume of its own. */ volume: number | null; muted: boolean; playing: NowPlaying };
type PlayerControls = {
  report: () => PlayerReport;
  perform: (command: string, argument: number | null) => void;
};

let player: PlayerControls | null = null;
let lastReport = "";

function deviceKind() {
  if (isTelevision(navigator.userAgent)) return "tv";
  return /Mobi|Android|iPhone|iPad/i.test(navigator.userAgent) || (navigator.maxTouchPoints > 1 && /Macintosh/.test(navigator.userAgent))
    ? "phone" : "computer";
}

function deviceName(kind: string) {
  const agent = navigator.userAgent;
  if (kind === "tv") return t("VOLT on TV");
  if (/iPhone/.test(agent)) return "iPhone";
  if (/iPad|Macintosh/.test(agent) && kind === "phone") return "iPad";
  if (/Android/.test(agent)) return t("Android phone");
  return browserClientDevice().name.replace(/^Volt/, "VOLT");
}

function announce(force = false) {
  const kind = deviceKind();
  const report = player?.report();
  const data = { kind, name: deviceName(kind), ...report };
  // The position moves by itself; a change in anything else is news.
  const signature = JSON.stringify({ ...data, playing: report && { ...report.playing, positionMs: 0 } });
  if (!force && signature === lastReport) return;
  lastReport = signature;
  syncPlay.send({ MessageType: "VoltPlayerState", Data: data });
}

function typeText(text: string): boolean {
  const usable = (element: Element | null): element is HTMLInputElement | HTMLTextAreaElement =>
    (element instanceof HTMLInputElement && /^(text|search|email|url|tel|number|password)$/.test(element.type) || element instanceof HTMLTextAreaElement)
    && !element.disabled && !element.readOnly && element.checkVisibility?.() !== false;
  const field = usable(document.activeElement) ? document.activeElement
    : Array.from(document.querySelectorAll('input[type="search"], [role="search"] input')).find(usable);
  if (!field) return false;
  // React only notices a change made through the element's own setter.
  const prototype = field instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
  Object.getOwnPropertyDescriptor(prototype, "value")?.set?.call(field, text);
  field.dispatchEvent(new Event("input", { bubbles: true }));
  return true;
}

const KEYS: Record<string, string> = {
  MoveUp: "ArrowUp", MoveDown: "ArrowDown", MoveLeft: "ArrowLeft", MoveRight: "ArrowRight", Select: "Enter", Back: "Escape",
};

/** App level: mounted while signed in. */
export function RemoteReceiver({ signedIn }: { signedIn: boolean }) {
  const navigate = useNavigate();
  const location = useLocation();
  const [notice, setNotice] = useState<{ header: string | null; text: string; ms: number } | null>(null);

  const play = (data: Record<string, unknown>) => {
    const playableRef = data.VoltPlayableRef;
    // There is no queue, so "play next" and "play last" have nothing to join.
    if (typeof playableRef !== "string" || !/^PlayNow$/i.test(String(data.PlayCommand ?? "PlayNow"))) return;
    const number = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
    const start = number(data.StartPositionTicks);
    const positionMs = start === null ? null : Math.round(start / TICKS_PER_MS);
    const launch: RemoteLaunch = {
      positionMs,
      audio: number(data.AudioStreamIndex),
      subtitle: number(data.SubtitleStreamIndex),
    };
    navigate(playerWatchRoute(playableRef), {
      replace: player !== null,
      state: { autostart: true, startMode: positionMs === 0 ? "beginning" : "resume", remoteLaunch: launch },
    });
  };

  const general = (name: string, args: Record<string, unknown>) => {
    const index = Number(args.Index);
    if (KEYS[name]) pressRemoteKey(KEYS[name]);
    else if (name === "GoHome") navigate(PLAYER_HOME_ROUTE);
    else if (name === "GoToSearch") navigate("/player/discover");
    else if (name === "GoToSettings") navigate("/player/settings");
    else if (name === "SendString") {
      const text = String(args.String ?? "").slice(0, 500);
      if (!typeText(text) && text.trim()) navigate(`/player/discover?q=${encodeURIComponent(text.trim())}`);
    } else if (name === "DisplayMessage") {
      const text = String(args.Text ?? "").trim();
      const ms = Number(args.TimeoutMs);
      if (text) setNotice({ header: args.Header ? String(args.Header) : null, text, ms: ms >= 1_000 ? Math.min(ms, 60_000) : MESSAGE_MS });
    } else if (name === "SetVolume") player?.perform(name, Number(args.Volume));
    else if (name === "SetAudioStreamIndex" || name === "SetSubtitleStreamIndex") {
      if (Number.isInteger(index)) player?.perform(name, index < 0 ? null : index);
    } else player?.perform(name, null);
  };

  const receive = useEffectEvent((message: SocketMessage) => {
    const data = message.Data ?? {};
    if (message.MessageType === "Play") play(data);
    else if (message.MessageType === "Playstate") {
      const ticks = data.SeekPositionTicks;
      player?.perform(String(data.Command), typeof ticks === "number" ? Math.round(ticks / TICKS_PER_MS) : null);
    } else if (message.MessageType === "GeneralCommand") general(String(data.Name), (data.Arguments ?? {}) as Record<string, unknown>);
  });

  useEffect(() => {
    if (!signedIn) return;
    const offOpen = syncPlay.onOpen(() => announce(true));
    const offMessage = syncPlay.onMessage(message => receive(message));
    announce(true);
    const timer = window.setInterval(() => announce(player !== null), REPORT_EVERY_MS);
    return () => { offOpen(); offMessage(); window.clearInterval(timer); };
  }, [signedIn]);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), notice.ms);
    return () => window.clearTimeout(timer);
  }, [notice]);

  if (!notice || location.pathname === PLAYER_SIGN_IN_ROUTE) return null;
  return <div className="remote-message" role="alert">
    {notice.header && <strong>{notice.header}</strong>}
    <p>{notice.text}</p>
  </div>;
}

/** Watch page: lets other devices see and control this player. */
export function useRemotePlayer({ playable, controller, runtime, video, start, onNext, onExit }: {
  playable: PlayerPlayable;
  controller: PlaybackControllerSnapshot;
  runtime: VoltRuntimeLike;
  video: HTMLVideoElement | null;
  start: () => unknown;
  onNext: () => unknown;
  onExit: () => void;
}) {
  const navigate = useNavigate();
  const location = useLocation();
  const tracks = controller.playback ?? controller.decision;

  const report = useEffectEvent((): PlayerReport => ({
    // The Android TV app's native player leaves the volume to the TV itself.
    volume: video && !video.dataset.nativeVideo ? video.volume : null,
    muted: video?.muted ?? false,
    playing: {
      itemId: playable.itemId,
      playableRef: playable.playableRef,
      title: playable.title,
      subtitle: playable.itemKind === "EPISODE" ? [playable.subtitle, playable.displayTitle].filter(Boolean).join(" · ") : null,
      artworkUrl: playable.posterUrl ?? null,
      positionMs: Math.max(0, Math.round(controller.logicalPositionMs)),
      durationMs: controller.logicalRuntimeMs ? Math.round(controller.logicalRuntimeMs) : null,
      paused: controller.paused,
      buffering: ["starting", "seeking", "recovering"].includes(controller.phase),
      actionRequired: controller.playbackActionRequired,
      audioTracks: (tracks?.audioTracks ?? []).map(track => ({ index: track.streamIndex, label: audioTrackLabel(track) })),
      subtitleTracks: (tracks?.subtitleTracks ?? [])
        .filter(track => track.status === "READY" || track.requiresTranscode)
        .map(track => ({ index: track.streamIndex, label: subtitleTrackLabel(track) })),
      audioTrack: controller.selectedAudioTrackIndex ?? null,
      subtitleTrack: controller.selectedSubtitleTrackIndex ?? null,
      hasNext: Boolean(playable.nextPlayableRef),
      hasPrevious: Boolean(playable.previousPlayableRef),
    },
  }));

  const perform = useEffectEvent((command: string, argument: number | null) => {
    const paused = controller.paused || controller.playbackActionRequired;
    const seek = (ms: number) => { void runtime.seekTo(Math.max(0, Math.min(ms, controller.logicalRuntimeMs ?? ms))); };
    switch (command) {
      case "Unpause": if (paused) start(); break;
      case "Pause": if (!paused) runtime.togglePause(); break;
      case "PlayPause": if (paused) start(); else runtime.togglePause(); break;
      case "Seek": if (argument !== null) seek(argument); break;
      case "Rewind": seek(controller.logicalPositionMs - 10_000); break;
      case "FastForward": seek(controller.logicalPositionMs + 10_000); break;
      case "Stop": onExit(); break;
      case "NextTrack": if (playable.nextPlayableRef) onNext(); break;
      case "PreviousTrack":
        if (playable.previousPlayableRef) {
          navigate(playerWatchRoute(playable.previousPlayableRef), { replace: true, state: { autostart: true, startMode: "beginning" } });
        } else seek(0);
        break;
      case "SetVolume":
        if (video && argument !== null && argument >= 0) { video.volume = Math.min(1, argument / 100); video.muted = false; }
        break;
      case "VolumeUp": case "VolumeDown":
        if (video) { video.volume = Math.max(0, Math.min(1, video.volume + (command === "VolumeUp" ? 0.05 : -0.05))); video.muted = false; }
        break;
      case "Mute": if (video) video.muted = true; break;
      case "Unmute": if (video) video.muted = false; break;
      case "ToggleMute": if (video) video.muted = !video.muted; break;
      case "SetAudioStreamIndex": void runtime.setAudioTrack(argument); break;
      case "SetSubtitleStreamIndex": void runtime.setSubtitleTrack(argument); break;
    }
  });

  useEffect(() => {
    const controls: PlayerControls = { report: () => report(), perform: (command, argument) => perform(command, argument) };
    player = controls;
    announce();
    return () => { if (player === controls) { player = null; announce(true); } };
  }, []);

  // Seeks are news too, but the ordinary passing of time is not.
  const expected = useRef({ positionMs: 0, at: 0 });
  useEffect(() => {
    const now = Date.now();
    const { positionMs, at } = expected.current;
    const moved = Math.abs(controller.logicalPositionMs - (positionMs + (controller.paused ? 0 : now - at))) > POSITION_TOLERANCE_MS;
    expected.current = { positionMs: controller.logicalPositionMs, at: now };
    announce(moved);
  }, [controller]);
  useEffect(() => {
    if (!video) return;
    const changed = () => announce();
    video.addEventListener("volumechange", changed);
    return () => video.removeEventListener("volumechange", changed);
  }, [video]);

  // A title another device sent here starts where it was, with the same tracks.
  const launch = (location.state as { remoteLaunch?: RemoteLaunch } | null)?.remoteLaunch;
  const handled = useRef<string | null>(null);
  const ready = Boolean(controller.playback) && !["starting", "failed", "stopped"].includes(controller.phase);
  useEffect(() => {
    if (!launch || !ready || handled.current === location.key) return;
    handled.current = location.key;
    void (async () => {
      if (launch.audio !== null && launch.audio !== (controller.selectedAudioTrackIndex ?? null)) await runtime.setAudioTrack(launch.audio);
      if (launch.subtitle !== null) {
        const wanted = launch.subtitle < 0 ? null : launch.subtitle;
        if (wanted !== (controller.selectedSubtitleTrackIndex ?? null)) await runtime.setSubtitleTrack(wanted);
      }
      const here = runtime.playbackControllerSnapshot().logicalPositionMs;
      if (launch.positionMs !== null && Math.abs(here - launch.positionMs) > POSITION_TOLERANCE_MS) await runtime.seekTo(launch.positionMs);
    })().catch(() => { /* It plays; only a detail differs, and the phone can change it. */ });
  }, [launch, ready, location.key, runtime]);
}
