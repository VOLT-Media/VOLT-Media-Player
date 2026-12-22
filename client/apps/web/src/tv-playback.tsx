import { useEffect, useEffectEvent, useRef, useState, type RefObject } from "react";
import type { PlaybackAudioTrackOption, PlaybackSubtitleTrackOption } from "@volt/web-foundation";
import type { PlaybackControllerSnapshot, PlayerChapter, VoltRuntimeLike } from "./runtime/module";
import { isTelevisionBackKey, markTelevisionBackHandled } from "./device";
import { directionalTarget } from "./navigation";
import "./tv-playback.css";

/** Ten-foot playback rules from the TV design: one remote, no hover, play first. */
export const TELEVISION_CHROME_HIDE_MS = 4000;
export const TELEVISION_SEEK_STEP_MS = 10_000;
export const TELEVISION_SEEK_COMMIT_MS = 300;

const ARROWS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];
const OK_KEYS = ["Enter", " ", "Select", "Accept"];
const focusable = 'button:not([disabled]),summary,input:not([disabled]),select:not([disabled]),a[href],[tabindex="0"]';

/** Holding a direction speeds up: 10 s steps, then 30 s, then a minute. */
export function televisionSeekStep(repeatCount: number): number {
  if (repeatCount >= 16) return 60_000;
  if (repeatCount >= 6) return 30_000;
  return TELEVISION_SEEK_STEP_MS;
}

/** The chapter the viewer is in when it is an intro or opening, so Skip intro can show. */
export function introChapterAt(chapters: PlayerChapter[], positionMs: number): PlayerChapter | null {
  return chapters.find(chapter => /\b(intro|opening|recap)\b/i.test(chapter.title ?? "")
    && positionMs >= chapter.startPositionMs
    && chapter.endPositionMs !== null && positionMs < chapter.endPositionMs - 1000) ?? null;
}

export function formatSeekDelta(deltaMs: number): string {
  const sign = deltaMs < 0 ? "−" : "+";
  const total = Math.round(Math.abs(deltaMs) / 1000);
  const minutes = Math.floor(total / 60), seconds = total % 60;
  return `${sign}${minutes}:${seconds.toString().padStart(2, "0")}`;
}

export type TelevisionSeekState = { targetMs: number; originMs: number } | null;

type KeyOptions = {
  enabled: boolean;
  stageRef: RefObject<HTMLDivElement | null>;
  playButtonRef: RefObject<HTMLButtonElement | null>;
  railRef: RefObject<HTMLDivElement | null>;
  controller: PlaybackControllerSnapshot;
  runtime: VoltRuntimeLike;
  timelineMaxMs: number;
  tracksOpen: boolean;
  closeTracks: () => void;
  settingsOpen: boolean;
  closeSettings: () => void;
  togglePlayback: () => void;
  noteInteraction: () => void;
  onExit: () => void;
};

/**
 * Remote handling for the TV player.
 * Hidden controls: OK pauses and shows controls, Left/Right seek, Up shows the timeline,
 * Down shows controls, Back exits. Shown controls: arrows move focus, Back hides them.
 */
export function useTelevisionPlaybackKeys(options: KeyOptions) {
  const [seek, setSeek] = useState<TelevisionSeekState>(null);
  const seekRef = useRef<TelevisionSeekState>(null);
  const commitTimer = useRef<number | null>(null);
  const repeatCount = useRef(0);
  const updateSeek = (next: TelevisionSeekState) => { seekRef.current = next; setSeek(next); };

  const clearCommitTimer = () => {
    if (commitTimer.current !== null) { window.clearTimeout(commitTimer.current); commitTimer.current = null; }
  };
  const commitSeek = useEffectEvent(() => {
    clearCommitTimer();
    const current = seekRef.current;
    if (!current) return;
    updateSeek(null);
    repeatCount.current = 0;
    options.runtime.updateScrub(current.targetMs);
    void options.runtime.commitScrub();
  });
  const cancelSeek = useEffectEvent(() => {
    clearCommitTimer();
    if (!seekRef.current) return;
    updateSeek(null);
    repeatCount.current = 0;
    options.runtime.cancelScrub();
  });
  const stepSeek = useEffectEvent((direction: -1 | 1, repeat: boolean) => {
    clearCommitTimer();
    repeatCount.current = repeat ? repeatCount.current + 1 : 0;
    const base = seekRef.current;
    const origin = base?.originMs ?? options.controller.logicalPositionMs;
    const max = Math.max(0, options.timelineMaxMs);
    const from = base?.targetMs ?? origin;
    const targetMs = Math.max(0, Math.min(max || from + TELEVISION_SEEK_STEP_MS, from + direction * televisionSeekStep(repeatCount.current)));
    if (!base) options.runtime.beginScrub(targetMs);
    options.runtime.updateScrub(targetMs);
    updateSeek({ originMs: origin, targetMs });
    options.runtime.showChrome();
    focusRail();
  });
  // The timeline may still be hidden on the first press; focus it once it is shown.
  const focusRail = () => {
    const input = () => options.railRef.current?.querySelector<HTMLElement>("input");
    input()?.focus({ preventScroll: true });
    window.requestAnimationFrame(() => { if (document.activeElement !== input()) input()?.focus({ preventScroll: true }); });
  };
  const scheduleCommit = useEffectEvent(() => {
    clearCommitTimer();
    if (seekRef.current) commitTimer.current = window.setTimeout(() => commitSeek(), TELEVISION_SEEK_COMMIT_MS);
  });

  const handleKey = useEffectEvent((event: KeyboardEvent) => {
    const { controller, runtime, stageRef } = options;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const stage = stageRef.current;
    if (!stage) return;
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const back = isTelevisionBackKey(event);
    const media = mediaKeyAction(event.key);
    if (media) {
      event.preventDefault();
      options.noteInteraction();
      if (media === "toggle") options.togglePlayback();
      else if (media === "play" && controller.paused) options.togglePlayback();
      else if (media === "pause" && !controller.paused) options.togglePlayback();
      else if (media === "forward" || media === "rewind") { stepSeek(media === "forward" ? 1 : -1, event.repeat); scheduleCommit(); }
      else if (media === "stop") options.onExit();
      return;
    }
    if (back) {
      event.preventDefault();
      event.stopPropagation();
      markTelevisionBackHandled();
      if (seekRef.current) { cancelSeek(); return; }
      if (options.tracksOpen) { options.closeTracks(); return; }
      if (options.settingsOpen) { options.closeSettings(); return; }
      if (controller.chromeVisible && !controller.paused && controller.phase !== "failed") {
        runtime.hideChrome();
        stage.focus({ preventScroll: true });
        return;
      }
      options.onExit();
      return;
    }
    const inPanel = active?.closest(".tv-tracks-panel,.watch-settings[open],.tv-next-up,.tv-playback-error");
    if (seekRef.current) {
      if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        stepSeek(event.key === "ArrowLeft" ? -1 : 1, event.repeat);
        return;
      }
      if (OK_KEYS.includes(event.key)) { event.preventDefault(); commitSeek(); return; }
      if (ARROWS.includes(event.key)) { event.preventDefault(); commitSeek(); }
    }
    const chromeShown = controller.chromeVisible || controller.paused;
    const focusInside = !!active && active !== stage && stage.contains(active);
    if (!focusInside) {
      if (OK_KEYS.includes(event.key)) {
        event.preventDefault();
        options.noteInteraction();
        if (!controller.paused && !controller.playbackActionRequired) runtime.togglePause();
        else if (controller.playbackActionRequired) options.togglePlayback();
        focusLater(options.playButtonRef.current);
        return;
      }
      if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        stepSeek(event.key === "ArrowLeft" ? -1 : 1, event.repeat);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        options.noteInteraction();
        focusRail();
        return;
      }
      if (event.key === "ArrowDown") {
        event.preventDefault();
        options.noteInteraction();
        focusLater(options.playButtonRef.current);
        return;
      }
      return;
    }
    if (!ARROWS.includes(event.key)) { if (chromeShown) options.noteInteraction(); return; }
    options.noteInteraction();
    const onRail = !!active?.closest(".watch-rail-shell");
    if (onRail && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      event.preventDefault();
      stepSeek(event.key === "ArrowLeft" ? -1 : 1, event.repeat);
      return;
    }
    if (onRail && event.key === "ArrowDown") {
      event.preventDefault();
      options.playButtonRef.current?.focus({ preventScroll: true });
      return;
    }
    // Native selects and ranges keep their own arrows inside open settings.
    if (active && /^(SELECT)$/.test(active.tagName)) return;
    const scope = (inPanel as HTMLElement | null) ?? stage;
    const candidates = Array.from(scope.querySelectorAll<HTMLElement>(focusable)).filter(item => {
      const rect = item.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0 && !item.closest("[inert],[hidden]")
        && (!item.closest("details:not([open])") || item.tagName === "SUMMARY")
        && (inPanel || !item.closest(".tv-tracks-panel"));
    });
    const next = active ? directionalTarget(active, candidates, event.key) : undefined;
    event.preventDefault();
    if (next) next.focus({ preventScroll: true });
    else if (event.key === "ArrowUp" && !inPanel) options.railRef.current?.querySelector<HTMLElement>("input")?.focus({ preventScroll: true });
  });

  const handleKeyUp = useEffectEvent((event: KeyboardEvent) => {
    if (!seekRef.current) return;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight" || mediaKeyAction(event.key) === "forward" || mediaKeyAction(event.key) === "rewind") {
      scheduleCommit();
    }
  });

  useEffect(() => {
    if (!options.enabled) return;
    const down = (event: KeyboardEvent) => handleKey(event);
    const up = (event: KeyboardEvent) => handleKeyUp(event);
    // Capture so Back and arrows reach the player before generic focus handlers.
    window.addEventListener("keydown", down, true);
    window.addEventListener("keyup", up, true);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("keyup", up, true);
      clearCommitTimer();
    };
  }, [options.enabled]);

  return { seek, commitSeek, cancelSeek };
}

function focusLater(element: HTMLElement | null) {
  element?.focus({ preventScroll: true });
  window.requestAnimationFrame(() => { if (element && document.activeElement !== element) element.focus({ preventScroll: true }); });
}

function mediaKeyAction(key: string): "toggle" | "play" | "pause" | "forward" | "rewind" | "stop" | null {
  switch (key) {
    case "MediaPlayPause": return "toggle";
    case "MediaPlay": return "play";
    case "MediaPause": return "pause";
    case "MediaFastForward": return "forward";
    case "MediaRewind": return "rewind";
    case "MediaStop": return "stop";
    default: return null;
  }
}

type TrackOptions = {
  audioTracks?: PlaybackAudioTrackOption[];
  subtitleTracks?: PlaybackSubtitleTrackOption[];
} | null | undefined;

function languageName(code: string | null): string | null {
  if (!code || code === "und") return null;
  try {
    return new Intl.DisplayNames(undefined, { type: "language" }).of(code.length === 3 ? iso6392[code.toLowerCase()] ?? code : code) ?? code.toUpperCase();
  } catch { return code.toUpperCase(); }
}

const iso6392: Record<string, string> = {
  eng: "en", fre: "fr", fra: "fr", ger: "de", deu: "de", spa: "es", ita: "it", jpn: "ja", kor: "ko", chi: "zh", zho: "zh",
  por: "pt", rus: "ru", dut: "nl", nld: "nl", swe: "sv", nor: "no", dan: "da", fin: "fi", pol: "pl", tur: "tr", ara: "ar",
  hin: "hi", heb: "he", gre: "el", ell: "el", cze: "cs", ces: "cs", hun: "hu", tha: "th", vie: "vi", ind: "id", ukr: "uk",
};

/** Plain names for the remote: language first, a short description, no codecs. */
export function televisionAudioLabel(track: PlaybackAudioTrackOption, index: number): { name: string; detail: string } {
  const language = languageName(track.language);
  const layout = track.channels && track.channels > 2 ? "Surround" : track.channels === 2 ? "Stereo" : track.channels === 1 ? "Mono" : "";
  const title = track.title && track.title.toLowerCase() !== language?.toLowerCase() ? track.title : "";
  return { name: language ?? track.title ?? `Track ${index + 1}`, detail: [language ? title : "", layout].filter(Boolean).join(" · ") };
}

export function televisionSubtitleLabel(track: PlaybackSubtitleTrackOption, index: number): { name: string; detail: string } {
  const language = languageName(track.language);
  const detail = track.isForced ? "Signs and foreign dialogue" : track.isSdh ? "For the deaf and hard of hearing"
    : track.status === "PENDING" ? "Getting ready…" : track.status === "UNAVAILABLE" ? "Unavailable" : "";
  const name = track.isForced ? `${language ?? "Forced"}${language ? " · forced only" : " only"}` : language ?? track.title ?? `Subtitles ${index + 1}`;
  return { name, detail: detail || (language && track.title && track.title.toLowerCase() !== language.toLowerCase() ? track.title : "") };
}

/** Audio and subtitles over the picture. Focus starts on the current audio track. */
export function TelevisionTracksPanel({ trackOptions, selectedAudio, selectedSubtitle, onAudio, onSubtitle, onMore, onClose }: {
  trackOptions: TrackOptions;
  selectedAudio: number | null;
  selectedSubtitle: number | null;
  onAudio: (index: number | null) => void;
  onSubtitle: (index: number | null) => void;
  onMore: () => void;
  onClose: () => void;
}) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    const current = panel.current?.querySelector<HTMLElement>('[data-group="audio"][aria-checked="true"]')
      ?? panel.current?.querySelector<HTMLElement>('[role="menuitemradio"]');
    current?.focus({ preventScroll: true });
  }, []);
  const audio = trackOptions?.audioTracks ?? [];
  const subtitles = trackOptions?.subtitleTracks ?? [];
  const audioSelection = selectedAudio ?? audio.find(track => track.isDefault)?.streamIndex ?? audio[0]?.streamIndex ?? null;
  return <aside ref={panel} className="tv-tracks-panel" aria-label="Audio and subtitles" role="menu"
    onKeyDown={event => { if (event.key === "Escape") { event.preventDefault(); onClose(); } }}>
    <span className="tv-tracks-heading">Audio</span>
    {audio.length === 0 ? <p className="tv-tracks-empty">This title has one audio track.</p> : audio.map((track, index) => {
      const { name, detail } = televisionAudioLabel(track, index);
      return <TrackOption key={track.streamIndex} group="audio" checked={audioSelection === track.streamIndex}
        name={name} detail={detail} onChoose={() => onAudio(track.streamIndex)} />;
    })}
    <span className="tv-tracks-heading">Subtitles</span>
    <TrackOption group="subtitles" checked={selectedSubtitle === null} name="Off" onChoose={() => onSubtitle(null)} />
    {subtitles.map((track, index) => {
      const { name, detail } = televisionSubtitleLabel(track, index);
      const unavailable = track.status === "UNAVAILABLE" && !track.requiresTranscode;
      return <TrackOption key={track.streamIndex} group="subtitles" checked={selectedSubtitle === track.streamIndex}
        disabled={unavailable} name={name} detail={detail} onChoose={() => onSubtitle(track.streamIndex)} />;
    })}
    <button type="button" className="tv-tracks-more" role="menuitem" onClick={onMore}>
      More: speed, quality, playback info<span aria-hidden="true">›</span>
    </button>
  </aside>;
}

function TrackOption({ group, checked, name, detail, disabled = false, onChoose }: {
  group: string; checked: boolean; name: string; detail?: string; disabled?: boolean; onChoose: () => void;
}) {
  return <button type="button" role="menuitemradio" data-group={group} aria-checked={checked} disabled={disabled}
    className="tv-track-option" onClick={onChoose}>
    <span className="tv-track-check" aria-hidden="true">{checked ? <svg viewBox="0 0 24 24"><path d="m5 12 4.5 4.5L19 7" /></svg> : null}</span>
    <span className="tv-track-copy"><strong>{name}</strong>{detail ? <small>{detail}</small> : null}</span>
  </button>;
}

/** Plain words, the saved position, and Try again focused. Details only on request. */
export function TelevisionPlaybackError({ message, positionMs, onRetry, onLowerQuality, onBack }: {
  message: string; positionMs: number; onRetry: () => void; onLowerQuality: () => void; onBack: () => void;
}) {
  const retry = useRef<HTMLButtonElement>(null);
  const [details, setDetails] = useState(false);
  useEffect(() => { retry.current?.focus({ preventScroll: true }); }, []);
  return <div className="tv-playback-error" role="alertdialog" aria-labelledby="tv-playback-error-title" aria-describedby="tv-playback-error-body">
    <svg className="tv-playback-error-icon" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" /><path d="M12 7.5v5.5M12 16.5v.01" /></svg>
    <h2 id="tv-playback-error-title">This won't play right now</h2>
    <p id="tv-playback-error-body">{plainPlaybackError(message)}{positionMs > 0 ? ` Your place is saved at ${clock(positionMs)}.` : ""}</p>
    <div className="tv-playback-error-actions">
      <button ref={retry} type="button" className="tv-pill tv-pill-primary" onClick={onRetry}>Try again</button>
      <button type="button" className="tv-pill" onClick={onLowerQuality}>Play in lower quality</button>
      <button type="button" className="tv-pill" onClick={onBack}>Back</button>
    </div>
    <button type="button" className="tv-playback-error-details" aria-expanded={details} onClick={() => setDetails(value => !value)}>
      <span aria-hidden="true">ⓘ</span> Technical details
    </button>
    {details ? <pre className="tv-playback-error-technical">{message}</pre> : null}
  </div>;
}

export function plainPlaybackError(message: string): string {
  if (/network|fetch|connect|timeout|offline|socket|unreachable/i.test(message)) return "The connection to your server dropped.";
  if (/codec|decode|unsupported|format|MEDIA_ERR/i.test(message)) return "This device couldn't play this file's format.";
  if (/permission|forbidden|401|403|unauthori[sz]ed/i.test(message)) return "Your account can't play this right now.";
  if (/not found|404|missing/i.test(message)) return "The file couldn't be found on your server.";
  return "Something went wrong while starting playback.";
}

/** Shows during the credits so Play next can take focus without interrupting anything. */
export function TelevisionNextUp({ title, label, countdownSeconds, autoplay, takeFocus, onPlay, onWatchCredits }: {
  title: string; label: string; countdownSeconds: number | null; autoplay: boolean; takeFocus: boolean;
  onPlay: () => void; onWatchCredits: () => void;
}) {
  const play = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (takeFocus) play.current?.focus({ preventScroll: true }); }, [takeFocus]);
  return <section className="tv-next-up" aria-label="Next episode">
    <span className="tv-next-up-kicker">Next episode{autoplay && countdownSeconds !== null ? ` · ${countdownSeconds} s` : ""}</span>
    <strong>{title}</strong>
    <span className="tv-next-up-label">{label}</span>
    <div className="tv-next-up-actions">
      <button ref={play} type="button" className="tv-pill tv-pill-primary" onClick={onPlay}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14l11-7Z" /></svg>Play next
      </button>
      <button type="button" className="tv-pill" onClick={onWatchCredits}>Watch credits</button>
    </div>
  </section>;
}

/** A small ring only: no text or stats while the picture catches up. */
export function TelevisionBuffering() {
  return <div className="tv-buffering" role="status" aria-label="Loading"><span /></div>;
}

export function TelevisionSeekPreview({ seek, maxMs }: { seek: NonNullable<TelevisionSeekState>; maxMs: number }) {
  const percent = maxMs > 0 ? Math.max(0, Math.min(100, seek.targetMs / maxMs * 100)) : 0;
  return <div className="tv-seek-preview" style={{ left: `${percent}%` }} aria-live="polite">
    <strong>{clock(seek.targetMs)}</strong>
    <span>{formatSeekDelta(seek.targetMs - seek.originMs)}</span>
  </div>;
}

export function TelevisionSeekHints() {
  return <div className="tv-key-hints" aria-hidden="true">
    <span><kbd>◀ ▶</kbd>Hold to go faster</span><span><kbd>OK</kbd>Jump here</span><span><kbd>Back</kbd>Cancel</span>
  </div>;
}

export function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600), m = Math.floor(total % 3600 / 60), s = total % 60;
  return h > 0 ? `${h}:${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}` : `${m}:${s.toString().padStart(2, "0")}`;
}

export function remainingLabel(positionMs: number, maxMs: number): string {
  return maxMs > 0 ? `−${clock(Math.max(0, maxMs - positionMs))}` : "";
}

