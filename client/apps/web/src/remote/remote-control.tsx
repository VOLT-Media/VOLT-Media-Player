import { msg, t } from "@volt/web-foundation";
import { useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { ArtworkAccessToken, useArtworkUrl } from "../browse";
import { isTelevision } from "../device";
import { syncPlay } from "../sync-play";
import { formatPlaybackClock as clock } from "../player/labels";
import { RemoteIcon, TargetList, targetIcon, useTargetSummary, useWatchTargets } from "./device-picker";
import {
  remote, remoteTrackLabel, useConnectedTarget, useLivePosition, useRemoteState, type NowPlaying, type RemoteCommand, type RemoteKey, type RemoteTarget,
} from "./remote-client";
import "./remote.css";

export const REMOTE_ROUTE = "/player/remote";
const SKIP_MS = 10_000;

const send = (command: RemoteCommand) => { void remote.command(command); };

function Artwork({ playing }: { playing: NowPlaying | null }) {
  const url = useArtworkUrl(playing?.artworkUrl, useContext(ArtworkAccessToken));
  return url ? <img src={url} alt="" /> : <span className="remote-no-art"><RemoteIcon name="tv" /></span>;
}

function PlayPause({ playing }: { playing: NowPlaying | null }) {
  const paused = !playing || playing.paused || playing.actionRequired;
  return <button type="button" className="remote-round remote-play" disabled={!playing} aria-label={paused ? t("Play") : t("Pause")}
    onClick={() => send({ command: paused ? "play" : "pause" })}><RemoteIcon name={paused ? "play" : "pause"} /></button>;
}

/** Bar at the foot of the browse pages while a screen is connected. */
export function RemoteBar() {
  const location = useLocation();
  const { connected, error } = useRemoteState();
  const target = useConnectedTarget();
  const position = useLivePosition(target);
  const summary = useTargetSummary();
  const onRemotePage = location.pathname.replace(/\/+$/, "") === REMOTE_ROUTE;
  useWatchTargets(Boolean(connected));
  if (onRemotePage || (!connected && !error)) return null;
  if (!connected) return <div className="remote-bar" role="alert"><p className="remote-bar-message">{error}</p>
    <button type="button" className="remote-round" aria-label={t("Dismiss")} onClick={() => remote.clearError()}><RemoteIcon name="close" /></button></div>;
  const playing = target?.playing ?? null;
  return <section className="remote-bar" aria-label={t("Playing on {device}", { device: connected.name })}>
    <Link to={REMOTE_ROUTE} className="remote-bar-open" aria-label={t("Open remote control for {device}", { device: connected.name })}>
      <span className="remote-bar-art"><Artwork playing={playing} /></span>
      <span className="remote-bar-text"><strong>{error ?? summary}</strong><small><RemoteIcon name={target ? targetIcon(target.kind) : "cast"} />{connected.name}</small></span>
    </Link>
    {playing && <PlayPause playing={playing} />}
    <button type="button" className="remote-round" aria-label={t("Disconnect from {device}", { device: connected.name })} title={t("Disconnect")} onClick={() => remote.disconnect()}><RemoteIcon name="close" /></button>
    {playing?.durationMs ? <span className="remote-bar-progress" style={{ width: `${Math.min(100, position / playing.durationMs * 100)}%` }} /> : null}
  </section>;
}

/** Moves freely while dragged and reports once, when released. */
function RemoteSlider({ label, value, max, step, disabled, text, onCommit, children }: {
  label: string; value: number; max: number; step: number; disabled?: boolean;
  text: (value: number) => string; onCommit: (value: number) => void; children?: (value: number) => ReactNode;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState<number | null>(null);
  const commit = useRef(onCommit);
  useEffect(() => { commit.current = onCommit; });
  useEffect(() => {
    // React's onChange is the browser's "input"; the native "change" is the release.
    const node = input.current;
    const released = () => { if (node) commit.current(Number(node.value)); setDraft(null); };
    node?.addEventListener("change", released);
    return () => node?.removeEventListener("change", released);
  }, []);
  const shown = draft ?? value;
  return <>
    <input ref={input} type="range" aria-label={label} aria-valuetext={text(shown)} min={0} max={max} step={step} disabled={disabled}
      value={shown} onChange={event => setDraft(Number(event.currentTarget.value))} />
    {children?.(shown)}
  </>;
}

function Transport({ target, playing }: { target: RemoteTarget; playing: NowPlaying }) {
  const position = useLivePosition(target);
  const duration = playing.durationMs ?? 0;
  const skip = (by: number) => send({ command: "seek", positionMs: Math.round(Math.max(0, Math.min(position + by, duration || Infinity))) });
  return <>
    <div className="remote-timeline">
      <RemoteSlider label={t("Position")} value={Math.round(position)} max={Math.max(duration, 1)} step={1_000} disabled={!duration}
        text={value => t("{time} of {total}", { time: clock(value), total: clock(duration) })} onCommit={value => send({ command: "seek", positionMs: value })}>
        {value => <div className="remote-times"><span>{clock(value)}</span><span>{duration ? clock(duration) : t("Live")}</span></div>}
      </RemoteSlider>
    </div>
    <div className="remote-transport">
      <button type="button" className="remote-round" aria-label={t("Previous")} disabled={!playing.hasPrevious} onClick={() => send({ command: "previous" })}><RemoteIcon name="previous" /></button>
      <button type="button" className="remote-round remote-skip" aria-label={t("Back 10 seconds")} disabled={!duration} onClick={() => skip(-SKIP_MS)}>−10</button>
      <PlayPause playing={playing} />
      <button type="button" className="remote-round remote-skip" aria-label={t("Forward 10 seconds")} disabled={!duration} onClick={() => skip(SKIP_MS)}>+10</button>
      <button type="button" className="remote-round" aria-label={t("Next")} disabled={!playing.hasNext} onClick={() => send({ command: "next" })}><RemoteIcon name="next" /></button>
    </div>
  </>;
}

function Tracks({ playing }: { playing: NowPlaying }) {
  if (playing.audioTracks.length < 2 && !playing.subtitleTracks.length) return null;
  return <div className="remote-tracks">
    {playing.audioTracks.length > 1 && <label><span>{t("Audio")}</span>
      <select value={playing.audioTrack ?? ""} onChange={event => send({ command: "audio", index: Number(event.currentTarget.value) })}>
        {playing.audioTrack === null && <option value="" disabled>{t("Default")}</option>}
        {playing.audioTracks.map(track => <option key={track.index} value={track.index}>{remoteTrackLabel(track.label)}</option>)}
      </select></label>}
    {playing.subtitleTracks.length > 0 && <label><span>{t("Subtitles")}</span>
      <select value={playing.subtitleTrack ?? ""} onChange={event => send({ command: "subtitle", index: event.currentTarget.value === "" ? null : Number(event.currentTarget.value) })}>
        <option value="">{t("Off")}</option>
        {playing.subtitleTracks.map(track => <option key={track.index} value={track.index}>{remoteTrackLabel(track.label)}</option>)}
      </select></label>}
  </div>;
}

const PAD: { key: RemoteKey; label: string; icon?: "up" | "down" | "left" | "right" }[] = [
  { key: "up", label: msg("Up"), icon: "up" }, { key: "left", label: msg("Left"), icon: "left" }, { key: "select", label: "OK" },
  { key: "right", label: msg("Right"), icon: "right" }, { key: "down", label: msg("Down"), icon: "down" },
];

function NavigationPad() {
  const [text, setText] = useState("");
  const press = (key: RemoteKey) => { navigator.vibrate?.(10); send({ command: "press", key }); };
  const type = (event: FormEvent) => { event.preventDefault(); send({ command: "text", text }); setText(""); };
  return <section className="remote-navigation" aria-label={t("Move around the TV")}>
    <div className="remote-pad">
      {PAD.map(({ key, label, icon }) => <button key={key} type="button" data-key={key} aria-label={t(label)} onClick={() => press(key)}>{icon ? <RemoteIcon name={icon} /> : t(label)}</button>)}
    </div>
    <div className="remote-pad-actions">
      <button type="button" className="secondary-button" onClick={() => press("back")}><RemoteIcon name="back" />{t("Back")}</button>
      <button type="button" className="secondary-button" onClick={() => press("home")}><RemoteIcon name="home" />{t("Home")}</button>
    </div>
    <form className="remote-text" role="search" onSubmit={type}>
      <input type="text" aria-label={t("Type on the TV")} placeholder={t("Type or search on the TV")} value={text} maxLength={500} autoComplete="off" enterKeyHint="send" onChange={event => setText(event.currentTarget.value)} />
      <button type="submit" className="secondary-button" disabled={!text.trim()}>{t("Send")}</button>
    </form>
  </section>;
}

export function RemotePage() {
  const { connected, error } = useRemoteState();
  const target = useConnectedTarget();
  const summary = useTargetSummary();
  useWatchTargets(true);
  if (!connected) return <section className="remote-page">
    <h1>{t("Remote control")}</h1>
    {error && <p className="remote-error" role="alert">{error}</p>}
    <p className="remote-hint">{t("Choose a screen to control. Titles you start here will play on it.")}</p>
    <TargetList onPick={item => remote.connect(item)} />
  </section>;
  const playing = target?.playing ?? null;
  return <section className="remote-page" aria-label={t("Remote control for {device}", { device: connected.name })}>
    <header className="remote-heading"><p><RemoteIcon name={target ? targetIcon(target.kind) : "cast"} />{connected.name}</p>
      <button type="button" className="secondary-button" onClick={() => remote.disconnect()}>{t("Disconnect")}</button></header>
    {error && <p className="remote-error" role="alert">{error}</p>}
    <div className={playing ? "remote-now" : "remote-now is-idle"}>
      {playing && <div className="remote-art"><Artwork playing={playing} /></div>}
      <div className="remote-details">
        <h1>{playing?.title ?? connected.name}</h1>
        {playing?.subtitle && <p className="remote-subtitle">{playing.subtitle}</p>}
        {(!playing || playing.actionRequired || target?.error) && <p className="remote-hint" role="status">{summary}</p>}
        {target && playing && <><Transport key={playing.playableRef} target={target} playing={playing} /><Tracks playing={playing} /></>}
        {target && target.volume !== null && <div className="remote-volume">
          <button type="button" className="remote-round" aria-label={target.muted ? t("Unmute") : t("Mute")} onClick={() => send({ command: "mute", muted: !target.muted })}><RemoteIcon name={target.muted ? "muted" : "volume"} /></button>
          <RemoteSlider label={t("Volume")} value={target.muted ? 0 : Math.round(target.volume * 100)} max={100} step={1} text={value => `${value}%`} onCommit={value => send({ command: "volume", level: value / 100 })} />
        </div>}
        {playing && <button type="button" className="secondary-button remote-stop" onClick={() => send({ command: "stop" })}><RemoteIcon name="stop" />{t("Stop playing")}</button>}
      </div>
    </div>
    {target?.navigable && <NavigationPad />}
  </section>;
}

/**
 * Around the watch page: while a screen is connected, "Play" starts the title there.
 * Titles that another device or a watch party opened here always play here.
 */
export function RemoteGate({ playableRef, children }: { playableRef: string; children: ReactNode }) {
  const location = useLocation();
  const navigate = useNavigate();
  const state = location.state as { startMode?: string; remoteLaunch?: unknown } | null;
  const { connected } = useRemoteState();
  const redirect = () => connected && !state?.remoteLaunch && !syncPlay.snapshot().groupId && !isTelevision(navigator.userAgent) ? connected : null;
  // Decided once per visit: connecting from the player's own cast button must not cover it.
  const [decision, setDecision] = useState(() => ({ key: location.key, target: redirect() }));
  let current = decision;
  if (decision.key !== location.key) { current = { key: location.key, target: redirect() }; setDecision(current); }
  const [attempt, setAttempt] = useState(0);
  const [failure, setFailure] = useState<string | null>(null);
  const request = useRef<{ key: string; promise: Promise<void> } | null>(null);
  const beginning = state?.startMode === "beginning" || new URLSearchParams(location.search).get("from") === "beginning";
  const { target } = current;

  useEffect(() => {
    if (!target || !playableRef) return;
    let active = true;
    setFailure(null);
    const key = `${current.key}:${attempt}`;
    // Strict Mode runs effects twice; the title must start once.
    if (request.current?.key !== key) {
      request.current = { key, promise: remote.play(target.id, { playableRef, ...(beginning ? { positionMs: 0 } : {}) }) };
    }
    request.current.promise.then(
      () => { if (active) navigate(REMOTE_ROUTE, { replace: true }); },
      error => { if (active) setFailure(error instanceof Error ? error.message : String(error)); },
    );
    return () => { active = false; };
  }, [target, playableRef, beginning, current.key, attempt, navigate]);

  if (!target) return <>{children}</>;
  return <div className="watch-shell browse-shell remote-gate">
    {failure ? <div className="remote-gate-card" role="alert">
      <h1>{t("Couldn’t play on {device}", { device: target.name })}</h1><p>{failure}</p>
      <div><button type="button" className="primary-button" autoFocus onClick={() => setAttempt(value => value + 1)}>{t("Try again")}</button>
        <button type="button" className="secondary-button" onClick={() => { remote.disconnect(); setDecision({ key: location.key, target: null }); }}>{t("Play here")}</button>
        <button type="button" className="secondary-button" onClick={() => navigate(-1)}>{t("Cancel")}</button></div>
    </div> : <p className="remote-hint" role="status">{t("Starting on {device}…", { device: target.name })}</p>}
  </div>;
}
