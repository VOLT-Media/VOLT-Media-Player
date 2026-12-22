import { t } from "@volt/web-foundation";
import { useCallback, useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { remote, useConnectedTarget, useRemoteState, type RemoteTarget } from "./remote-client";
import "./remote.css";

const ICONS = {
  cast: "M3 16a5 5 0 0 1 5 5m-5-10a10 10 0 0 1 10 10M3 7V4h18v14h-5",
  tv: "M2 5h20v13H2Zm6 17h8",
  computer: "M4 5h16v11H4ZM2 20h20",
  phone: "M7 2h10v20H7Zm4 17h2",
  airplay: "M6 17H3V4h18v13h-3m-6-2 5 6H7Z",
  play: "M7 4v16l13-8Z",
  pause: "M8 5v14m8-14v14",
  stop: "M6 6h12v12H6Z",
  next: "M5 5v14l11-7Zm14 0v14",
  previous: "M19 5v14L8 12ZM5 5v14",
  volume: "M11 4 5 9H2v6h3l6 5ZM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14",
  muted: "M11 4 5 9H2v6h3l6 5Zm5 5 6 6m0-6-6 6",
  up: "m5 15 7-7 7 7",
  down: "m5 9 7 7 7-7",
  left: "m15 5-7 7 7 7",
  right: "m9 5 7 7-7 7",
  back: "M20 12H4m7-7-7 7 7 7",
  home: "M3 10 12 3l9 7-2 0v11h-5v-7h-4v7H5V10Z",
  close: "m6 6 12 12M18 6 6 18",
} as const;

export function RemoteIcon({ name }: { name: keyof typeof ICONS }) {
  return <svg className="remote-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={ICONS[name]} /></svg>;
}

export function targetIcon(kind: RemoteTarget["kind"]) { return kind === "chromecast" ? "cast" : kind; }

function targetNote(target: RemoteTarget): string {
  if (target.error) return target.error;
  if (target.connecting) return t("Connecting…");
  if (target.busyWith) return t("In use: {name}", { name: target.busyWith });
  if (target.playing) return target.playing.paused ? t("Paused: {title}", { title: target.playing.title }) : t("Playing: {title}", { title: target.playing.title });
  return { tv: t("VOLT app"), chromecast: "Chromecast", computer: t("Web browser"), phone: t("Phone or tablet") }[target.kind];
}

/** Keeps the list of screens current while `active`. */
export function useWatchTargets(active: boolean) {
  useEffect(() => active ? remote.watch() : undefined, [active]);
}

export function TargetList({ onPick, busyId = null }: { onPick: (target: RemoteTarget) => void; busyId?: string | null }) {
  const { targets, connected } = useRemoteState();
  if (!targets) return <p className="remote-hint" role="status">{t("Looking for screens…")}</p>;
  if (!targets.length) return <div className="remote-hint">
    <p>{t("No screens found.")}</p>
    <p>{t("Open VOLT on your TV and sign in to your account, or turn on a Chromecast that is on the same network as your server.")}</p>
  </div>;
  return <ul className="remote-targets">
    {targets.map(target => <li key={target.id}>
      <button type="button" disabled={busyId !== null} aria-current={target.id === connected?.id || undefined} onClick={() => onPick(target)}>
        <RemoteIcon name={targetIcon(target.kind)} />
        <span><strong>{target.name}</strong><small>{busyId === target.id ? t("Starting…") : targetNote(target)}</small></span>
      </button>
    </li>)}
  </ul>;
}

type AirPlayVideo = HTMLVideoElement & {
  webkitShowPlaybackTargetPicker?: () => void;
  webkitCurrentPlaybackTargetIsWireless?: boolean;
};

/** Safari's own AirPlay picker. The TV fetches the stream itself; Safari stays the remote. */
export function useAirPlay(video: HTMLVideoElement | null) {
  const [available, setAvailable] = useState(false);
  const node = video as AirPlayVideo | null;
  useEffect(() => {
    if (!node?.webkitShowPlaybackTargetPicker) return;
    const changed = (event: Event) => setAvailable((event as Event & { availability?: string }).availability === "available");
    node.addEventListener("webkitplaybacktargetavailabilitychanged", changed);
    return () => { node.removeEventListener("webkitplaybacktargetavailabilitychanged", changed); setAvailable(false); };
  }, [node]);
  const subscribe = useCallback((listener: () => void) => {
    node?.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", listener);
    return () => node?.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", listener);
  }, [node]);
  const active = useSyncExternalStore(subscribe, () => node?.webkitCurrentPlaybackTargetIsWireless === true, () => false);
  return { available: available || active, active, show: () => node?.webkitShowPlaybackTargetPicker?.() };
}

/**
 * The cast icon and its list of screens. Without `onPick`, choosing a screen only
 * connects to it, and titles started afterwards play there.
 */
export function CastButton({ className = "", onPick, onOpenChange, airPlay }: {
  className?: string;
  onPick?: (target: RemoteTarget) => Promise<void>;
  onOpenChange?: (open: boolean) => void;
  airPlay?: ReturnType<typeof useAirPlay>;
}) {
  const [open, setOpen] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const { connected } = useRemoteState();
  useWatchTargets(open);

  // The top layer keeps the list visible over a full-screen video.
  useEffect(() => {
    const node = dialog.current;
    if (!open || !node) return;
    node.showModal();
    return () => node.close();
  }, [open]);
  const toggle = (next: boolean) => { setOpen(next); setError(null); onOpenChange?.(next); };

  const pick = async (target: RemoteTarget) => {
    setError(null);
    if (!onPick) { remote.connect(target); toggle(false); return; }
    setBusyId(target.id);
    try { await onPick(target); } catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); } finally { setBusyId(null); }
  };

  const active = Boolean(connected) || Boolean(airPlay?.active);
  const label = connected ? t("Playing on {device}", { device: connected.name }) : t("Play on another screen");
  return <>
    <button type="button" className={`remote-cast-button ${className}`} aria-label={label} title={label} aria-haspopup="dialog" data-active={active || undefined}
      onClick={() => toggle(true)}><RemoteIcon name="cast" /></button>
    {/* Clicks and keys in here are not for the player underneath. */}
    {open && <dialog ref={dialog} className="remote-dialog" aria-labelledby={titleId}
      onCancel={event => { event.preventDefault(); toggle(false); }}
      onKeyDown={event => { event.stopPropagation(); if (event.key === "Escape") { event.preventDefault(); toggle(false); } }}
      onPointerDown={event => event.stopPropagation()} onPointerUp={event => event.stopPropagation()} onPointerMove={event => event.stopPropagation()}
      onDoubleClick={event => event.stopPropagation()}
      onClick={event => { event.stopPropagation(); if (event.target === event.currentTarget) toggle(false); }}>
      <div className="remote-dialog-body">
        <header><h2 id={titleId}>{t("Play on another screen")}</h2>
          <button type="button" className="remote-round" aria-label={t("Close")} onClick={() => toggle(false)}><RemoteIcon name="close" /></button></header>
        {error && <p className="remote-error" role="alert">{error}</p>}
        <TargetList busyId={busyId} onPick={target => void pick(target)} />
        {airPlay?.available && <button type="button" className="remote-airplay" onClick={() => { airPlay.show(); toggle(false); }}>
          <RemoteIcon name="airplay" /><span><strong>AirPlay</strong><small>{airPlay.active ? t("Playing on an AirPlay screen") : t("Apple TV and AirPlay TVs")}</small></span></button>}
        {connected && <button type="button" className="secondary-button remote-disconnect" onClick={() => { remote.disconnect(); toggle(false); }}>{t("Disconnect from {device}", { device: connected.name })}</button>}
      </div>
    </dialog>}
  </>;
}

/** What the connected screen is doing, in one line. */
export function useTargetSummary(): string {
  const target = useConnectedTarget();
  const { targets } = useRemoteState();
  if (!target) return targets ? t("Reconnecting…") : t("Connecting…");
  if (target.error) return target.error;
  if (target.connecting) return t("Connecting…");
  if (target.busyWith) return t("In use: {name}", { name: target.busyWith });
  if (!target.playing) return t("Ready. Choose something to play.");
  if (target.playing.actionRequired) return t("Press play on that screen to start.");
  return target.playing.title;
}
