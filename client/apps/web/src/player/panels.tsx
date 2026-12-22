import { msg, t } from "@volt/web-foundation";
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { PlaybackAudioTrackOption, PlaybackSubtitleTrackOption } from "@volt/web-foundation";
import type { PlayerChapter, PlayerEpisodeEntry, PlayerPlayable, PlayerSeasonDetail, PlayerSeasonSummary, PlayerTitleDetail, VoltRuntimeLike } from "../runtime/module";
import { BrowseArtwork } from "../browse";
import { isTelevisionBackKey, markTelevisionBackHandled } from "../device";
import { directionalTarget } from "../navigation";
import { audioLabel, formatOffset, subtitleLabel } from "./labels";
import type { PlayerPreferences } from "./preferences";
import { SubtitleLines } from "./subtitles";
import "./player.css";

export type PlayerPanel = "tracks" | "episodes" | "chapters" | "shortcuts";

const FOCUSABLE = "button:not(:disabled), summary, select:not(:disabled), input:not(:disabled)";

function focusableIn(panel: HTMLElement): HTMLElement[] {
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE))
    .filter(item => item.tagName === "SUMMARY" || !item.closest("details:not([open])"));
}

/** A drawer beside the picture, or a sheet on phones. Playback continues behind it. */
export function PlayerPanelFrame({ title, onClose, onBack, children }: {
  title: string; onClose: () => void; onBack?: () => void; children: ReactNode;
}) {
  const panel = useRef<HTMLElement>(null);
  // Focus follows the content: the selected row when a panel or its inner page opens.
  useEffect(() => {
    const root = panel.current;
    if (!root) return;
    const start = root.querySelector<HTMLElement>('[aria-checked="true"], [aria-current="true"]') ??
      root.querySelector<HTMLElement>(".player-panel-body button:not(:disabled)") ?? root.querySelector<HTMLElement>("button");
    start?.focus({ preventScroll: true });
    start?.scrollIntoView?.({ block: "center" });
  }, [title]);

  const handleKey = (event: KeyboardEvent<HTMLElement>) => {
    const root = panel.current;
    const current = event.target as HTMLElement;
    if (!root || event.altKey || event.ctrlKey || event.metaKey) return;
    if (isTelevisionBackKey(event.nativeEvent)) {
      event.preventDefault();
      markTelevisionBackHandled();
      if (!event.repeat) (onBack ?? onClose)();
      return;
    }
    if (event.key === "Tab") {
      const items = focusableIn(root);
      const edge = event.shiftKey ? items[0] : items[items.length - 1];
      if (current === edge) { event.preventDefault(); (event.shiftKey ? items[items.length - 1] : items[0]).focus(); }
      return;
    }
    if (!["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)) return;
    const horizontal = event.key === "ArrowLeft" || event.key === "ArrowRight";
    if (current.matches("select, input") && horizontal) return;
    event.preventDefault();
    const items = focusableIn(root);
    const index = items.indexOf(current);
    const target = directionalTarget(current, items, event.key) ??
      (horizontal ? undefined : items[index + (event.key === "ArrowUp" ? -1 : 1)]);
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "nearest" });
  };

  return <aside ref={panel} className="player-panel" role="dialog" aria-label={title} onKeyDown={handleKey}
    onPointerDown={event => event.stopPropagation()}>
    <header className="player-panel-header">
      {onBack && <button type="button" className="player-panel-icon" aria-label={t("Back")} onClick={onBack}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m15 5-7 7 7 7" /></svg></button>}
      <h2>{title}</h2>
      <button type="button" className="player-panel-icon" aria-label={t("Close")} onClick={onClose}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18" /></svg></button>
    </header>
    <div className="player-panel-body">{children}</div>
  </aside>;
}

function OptionRow({ checked, name, detail, disabled = false, onChoose }: {
  checked: boolean; name: string; detail?: string; disabled?: boolean; onChoose: () => void;
}) {
  return <button type="button" role="radio" aria-checked={checked} disabled={disabled} className="player-option" onClick={onChoose}>
    <span className="player-option-check" aria-hidden="true">{checked && <svg viewBox="0 0 24 24"><path d="m5 12 4.5 4.5L19 7" /></svg>}</span>
    <span className="player-option-copy"><strong>{name}</strong>{detail ? <small>{detail}</small> : null}</span>
  </button>;
}

export function TracksPanel({ audioTracks, subtitleTracks, selectedAudio, selectedSubtitle, preferences, offsetMs, onAudio, onSubtitle, onPreferences, onOffset, onClose, search }: {
  audioTracks: PlaybackAudioTrackOption[];
  subtitleTracks: PlaybackSubtitleTrackOption[];
  selectedAudio: number | null;
  selectedSubtitle: number | null;
  preferences: PlayerPreferences;
  offsetMs: number;
  onAudio: (track: PlaybackAudioTrackOption) => void;
  onSubtitle: (track: PlaybackSubtitleTrackOption | null) => void;
  onPreferences: (change: Partial<PlayerPreferences>) => void;
  onOffset: (offsetMs: number) => void;
  onClose: () => void;
  search?: ReactNode;
}) {
  const [styling, setStyling] = useState(false);
  const selected = subtitleTracks.find(track => track.streamIndex === selectedSubtitle) ?? null;
  if (styling) return <PlayerPanelFrame title={t("Look and timing")} onClose={onClose} onBack={() => setStyling(false)}>
    <SubtitleStyle preferences={preferences} onChange={onPreferences} />
    <SubtitleTiming offsetMs={offsetMs} disabled={!selected || selected.requiresTranscode} onChange={onOffset} />
    {selected?.requiresTranscode && <p className="player-panel-note">{t("These subtitles are pictures drawn into the video, so their look and timing are fixed.")}</p>}
  </PlayerPanelFrame>;
  const audio = selectedAudio ?? audioTracks.find(track => track.isDefault)?.streamIndex ?? audioTracks[0]?.streamIndex ?? null;
  return <PlayerPanelFrame title={t("Audio and subtitles")} onClose={onClose}>
    <section role="radiogroup" aria-label={t("Audio")}>
      <h3>{t("Audio")}</h3>
      {audioTracks.length === 0 ? <p className="player-panel-note">{t("This title has one audio track.")}</p> :
        audioTracks.map((track, index) => <OptionRow key={track.streamIndex} checked={audio === track.streamIndex}
          {...audioLabel(track, index)} onChoose={() => onAudio(track)} />)}
    </section>
    <section role="radiogroup" aria-label={t("Subtitles")}>
      <h3>{t("Subtitles")}</h3>
      <OptionRow checked={selectedSubtitle === null} name={t("Off")} onChoose={() => onSubtitle(null)} />
      {subtitleTracks.map((track, index) => <OptionRow key={track.streamIndex} checked={selectedSubtitle === track.streamIndex}
        disabled={track.status === "UNAVAILABLE" && !track.requiresTranscode} {...subtitleLabel(track, index)} onChoose={() => onSubtitle(track)} />)}
    </section>
    <button type="button" className="player-panel-link" onClick={() => setStyling(true)}>
      <span>{t("Look and timing")}</span><span aria-hidden="true">›</span>
    </button>
    {search}
  </PlayerPanelFrame>;
}

const STYLE_CHOICES: { key: "subtitleSize" | "subtitleColor" | "subtitleBackground" | "subtitlePosition"; label: string; described: string; options: [string, string][] }[] = [
  { key: "subtitleSize", label: msg("Size"), described: msg("Subtitle size"), options: [["small", msg("Small")], ["medium", msg("Medium")], ["large", msg("Large")], ["huge", msg("Huge")]] },
  { key: "subtitleColor", label: msg("Colour"), described: msg("Subtitle colour"), options: [["white", msg("White")], ["yellow", msg("Yellow")], ["cyan", msg("Cyan")]] },
  { key: "subtitleBackground", label: msg("Background"), described: msg("Subtitle background"), options: [["outline", msg("Outline")], ["shade", msg("Shaded")], ["solid", msg("Solid")]] },
  { key: "subtitlePosition", label: msg("Position"), described: msg("Subtitle position"), options: [["bottom", msg("Bottom")], ["raised", msg("Higher")], ["top", msg("Top")]] },
];
const sample = () => [{ startMs: 0, endMs: 1, atTop: false, lines: [[{ text: t("This is how subtitles will look.") }]] }];

export function SubtitleStyle({ preferences, onChange }: {
  preferences: PlayerPreferences; onChange: (change: Partial<PlayerPreferences>) => void;
}) {
  return <section className="subtitle-style">
    <div className="subtitle-sample" data-size={preferences.subtitleSize}><SubtitleLines cues={sample()} look={preferences} /></div>
    {STYLE_CHOICES.map(({ key, label, described, options }) => <div className="player-choice" role="radiogroup" aria-label={t(described)} key={key}>
      <span>{t(label)}</span>
      <div>{options.map(([value, name]) => <button type="button" role="radio" key={value} aria-checked={preferences[key] === value}
        onClick={() => onChange({ [key]: value })}>{t(name)}</button>)}</div>
    </div>)}
  </section>;
}

function SubtitleTiming({ offsetMs, disabled, onChange }: { offsetMs: number; disabled: boolean; onChange: (offsetMs: number) => void }) {
  const step = (deltaMs: number, label: string, text: string) =>
    <button type="button" aria-label={label} disabled={disabled} onClick={() => onChange(offsetMs + deltaMs)}>{text}</button>;
  return <section className="subtitle-timing" aria-label={t("Subtitle timing")}>
    <h3>{t("Timing")}</h3>
    <output aria-live="polite">{formatOffset(offsetMs)}</output>
    <div>
      {step(-500, t("Show subtitles half a second earlier"), "−0.5")}
      {step(-100, t("Show subtitles a tenth of a second earlier"), "−0.1")}
      <button type="button" disabled={disabled || offsetMs === 0} onClick={() => onChange(0)}>{t("Reset")}</button>
      {step(100, t("Show subtitles a tenth of a second later"), "+0.1")}
      {step(500, t("Show subtitles half a second later"), "+0.5")}
    </div>
    <p className="player-panel-note">{t("Saved for this file. Use later if the words appear before they are spoken.")}</p>
  </section>;
}

export function EpisodesPanel({ playable, runtime, onChoose, onClose }: {
  playable: PlayerPlayable; runtime: VoltRuntimeLike; onChoose: (playableRef: string) => void; onClose: () => void;
}) {
  const [seasonSlug, setSeasonSlug] = useState(playable.seasonSlug ?? "");
  const [seasons, setSeasons] = useState<PlayerSeasonSummary[]>([]);
  const [season, setSeason] = useState<{ slug: string; episodes: PlayerEpisodeEntry[] } | null>(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const { library: { slug: librarySlug }, titleSlug } = playable;
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerTitle(librarySlug, titleSlug).then(result => {
      if (active) setSeasons((result as { playerTitle?: PlayerTitleDetail | null }).playerTitle?.seasons ?? []);
    }).catch(() => { /* The current season is still listed. */ });
    return () => { active = false; };
  }, [runtime, librarySlug, titleSlug]);
  useEffect(() => {
    let active = true;
    setFailed(false);
    void runtime.loadPlayerSeason(librarySlug, titleSlug, seasonSlug).then(result => {
      const detail = (result as { playerSeason?: PlayerSeasonDetail | null }).playerSeason;
      if (!active) return;
      if (detail) setSeason({ slug: seasonSlug, episodes: detail.episodes });
      else setFailed(true);
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [runtime, librarySlug, titleSlug, seasonSlug, attempt]);
  const episodes = season?.slug === seasonSlug ? season.episodes : null;
  return <PlayerPanelFrame title={episodes ? t("Episodes") : t("Episodes…")} onClose={onClose}>
    {seasons.length > 1 && <label className="player-panel-season">{t("Season")}
      <select value={seasonSlug} onChange={event => setSeasonSlug(event.currentTarget.value)}>
        {seasons.map(item => <option key={item.seasonSlug} value={item.seasonSlug}>{item.title}</option>)}
      </select></label>}
    {failed ? <p className="player-panel-note" role="alert">{t("Episodes could not be loaded.")}{" "}
      <button type="button" className="player-panel-retry" onClick={() => setAttempt(value => value + 1)}>{t("Try again")}</button></p> :
      !episodes ? <p className="player-panel-note" role="status">{t("Loading episodes…")}</p> :
      <ol className="player-episodes">{episodes.map(episode => {
        const current = episode.playableRef === playable.playableRef;
        const runtimeMs = episode.runtimeMs ?? episode.bookmark?.runtimeMs ?? 0;
        const progress = !current && episode.bookmark?.resumable && runtimeMs > 0 ? episode.bookmark.positionMs / runtimeMs * 100 : 0;
        return <li key={episode.playableRef}><button type="button" className="player-episode" aria-current={current || undefined}
          onClick={() => { if (current) onClose(); else onChoose(episode.playableRef); }}>
          <span className="player-episode-art"><BrowseArtwork url={episode.imageUrl ?? playable.backdropUrl ?? playable.posterUrl} title={episode.title} />
            {progress > 0 && <span className="player-episode-progress"><i style={{ width: `${Math.min(100, progress)}%` }} /></span>}</span>
          <span className="player-option-copy"><strong>{episode.episodeNumber}. {episode.title}</strong>
            <small>{[current ? t("Now playing") : episode.userData?.played ? t("Watched") : null,
              runtimeMs > 0 ? t("{minutes} min", { minutes: Math.max(1, Math.round(runtimeMs / 60_000)) }) : null].filter(Boolean).join(" · ")}</small></span>
        </button></li>;
      })}</ol>}
  </PlayerPanelFrame>;
}

export function ChaptersPanel({ chapters, currentIndex, label, clock, onChoose, onClose }: {
  chapters: PlayerChapter[]; currentIndex: number; label: (chapter: PlayerChapter, index: number) => string;
  clock: (positionMs: number) => string; onChoose: (index: number) => void; onClose: () => void;
}) {
  return <PlayerPanelFrame title={t("Chapters")} onClose={onClose}>
    <ol className="player-chapters">{chapters.map((chapter, index) => <li key={`${chapter.startPositionMs}-${index}`}>
      <button type="button" className="player-option" aria-current={index === currentIndex || undefined} onClick={() => onChoose(index)}>
        <span className="player-option-copy"><strong>{label(chapter, index)}</strong></span><small>{clock(chapter.startPositionMs)}</small>
      </button></li>)}</ol>
  </PlayerPanelFrame>;
}

const SHORTCUTS: [string[], string][] = [
  [["Space", "K"], msg("Play or pause")],
  [["←", "→"], msg("Back or forward 10 seconds")],
  [["J"], msg("Back 10 seconds")],
  [["L"], msg("Forward 30 seconds")],
  [["↑", "↓"], "Volume"],
  [["M"], "Mute"],
  [["F"], msg("Full screen")],
  [["C"], msg("Subtitles on or off")],
  [["P"], msg("Picture in picture")],
  [["Shift", "N"], msg("Next episode")],
  [["0", "9"], msg("Jump to a tenth of the way through, and so on")],
  [[",", "."], msg("One frame back or forward while paused")],
  [["<", ">"], msg("Slower or faster")],
  [["Page Up", "Page Down"], msg("Previous or next chapter")],
  [["?"], msg("This list")],
];

export function ShortcutsPanel({ onClose }: { onClose: () => void }) {
  return <PlayerPanelFrame title={t("Keyboard shortcuts")} onClose={onClose}>
    <dl className="player-shortcuts">{SHORTCUTS.map(([keys, action]) => <div key={action}>
      <dt>{keys.map(key => <kbd key={key}>{key}</kbd>)}</dt><dd>{t(action)}</dd></div>)}</dl>
  </PlayerPanelFrame>;
}
