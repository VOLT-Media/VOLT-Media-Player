import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { t } from "@volt/web-foundation";
import type { Album, Track } from "../music-page";
import { useMusicMediaSession } from "../music-media-session";
import { Action, useAudioState } from "../music-transport";
import { useBooksApi, type OpenedBook } from "./api";
import { BookCover } from "./cover";
import { audioFraction, audioLocator, audioPlace, bookRoute, chapterAt, chapterSpan, clock, hours, movedBy, PlaceKeeper, type AudioPlace } from "./place";

export const SPEEDS = [0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3];
const SAVE_EVERY_MS = 10_000;
/** After a pause this long, another device may have moved on. */
const CHECK_AFTER_MS = 30_000;
const SPEED_KEY = "volt.audiobook.speed";
const SLEEP_MINUTES = [15, 30, 45, 60];

type Sleep = { at: number } | "chapter" | null;

type AudiobookPlayer = {
  opened: OpenedBook | null;
  playing: boolean;
  place: AudioPlace;
  chapter: number;
  length: number;
  speed: number;
  sleep: Sleep;
  error: string;
  play: (id: string, at?: AudioPlace) => Promise<void>;
  toggle: () => void;
  seek: (place: AudioPlace) => void;
  skip: (seconds: number) => void;
  goToChapter: (index: number) => void;
  setSpeed: (speed: number) => void;
  setSleep: (sleep: Sleep) => void;
  stop: () => Promise<void>;
  /** Counts closed audiobooks, so a page can show the place that was just saved. */
  saves: number;
};

const Player = createContext<AudiobookPlayer | null>(null);

export function useAudiobookPlayer(): AudiobookPlayer {
  const player = useContext(Player);
  if (!player) throw new Error("Audiobooks need an AudiobookProvider.");
  return player;
}

function lastSpeed() {
  const saved = Number(localStorage.getItem(SPEED_KEY));
  return SPEEDS.includes(saved) ? saved : 1;
}

/** Holds the audiobook that is playing, so it goes on while the person looks around. */
export function AudiobookProvider({ accessToken, onPlaying, children }: {
  accessToken: string | null; onPlaying?: () => void; children: ReactNode;
}) {
  const api = useBooksApi(accessToken);
  const latestApi = useRef(api);
  latestApi.current = api;
  const audio = useRef<HTMLAudioElement>(null);
  const [opened, setOpened] = useState<OpenedBook | null>(null);
  const [part, setPart] = useState(0);
  const [speed, setSpeedState] = useState(1);
  const [sleep, setSleep] = useState<Sleep>(null);
  const [error, setError] = useState("");
  const [saves, setSaves] = useState(0);
  const media = useAudioState(audio);
  const keeper = useRef<PlaceKeeper | null>(null);
  /** The place still to be reached. Until then the player's own time means nothing. */
  const pending = useRef<number | null>(null);
  const wanted = useRef(false);
  const recovering = useRef(false);
  const pausedAt = useRef(0);
  const request = useRef(0);
  const current = useRef({ opened, part, speed });
  current.current = { opened, part, speed };

  const here = useCallback((): AudioPlace => ({ part: current.current.part, seconds: pending.current ?? audio.current?.currentTime ?? 0 }), []);

  const atEnd = () => Boolean(audio.current?.ended) && current.current.part === (current.current.opened?.parts.length ?? 0) - 1;

  const save = useCallback((finished = false): Promise<void> => {
    const { opened, speed } = current.current;
    if (!opened || pending.current !== null) return Promise.resolve();
    const place = here();
    finished ||= atEnd();
    const fraction = finished ? 1 : audioFraction(opened.parts, place);
    return keeper.current?.save({ locator: audioLocator(opened, place), fraction, finished, speed }) ?? Promise.resolve();
  }, [here]);

  const start = useCallback(() => {
    void audio.current?.play().catch((reason: unknown) => {
      // Files that cannot play are reported by the player's error event.
      if (reason instanceof DOMException && reason.name === "NotAllowedError") wanted.current = false;
    });
  }, []);

  const seek = useCallback((place: AudioPlace) => {
    const node = audio.current;
    if (!node) return;
    if (place.part === current.current.part && node.readyState > 0) {
      node.currentTime = place.seconds;
      void save();
      return;
    }
    pending.current = place.seconds;
    setPart(place.part);
  }, [save]);

  const resume = useCallback(async () => {
    wanted.current = true;
    const { opened } = current.current;
    // Start at once when the pause was short; the browser also ties sound to the click.
    if (opened && Date.now() - pausedAt.current > CHECK_AFTER_MS) {
      const newer = await keeper.current?.newer();
      if (current.current.opened !== opened || !wanted.current) return;
      if (newer) seek(audioPlace(opened, newer));
    }
    start();
  }, [seek, start]);

  const stop = useCallback(() => {
    request.current++;
    const open = Boolean(current.current.opened);
    const saving = save();
    wanted.current = false;
    pending.current = null;
    keeper.current = null;
    setOpened(null);
    setSleep(null);
    setError("");
    return saving.then(() => { if (open) setSaves(value => value + 1); });
  }, [save]);

  const play = useCallback(async (id: string, at?: AudioPlace) => {
    if (current.current.opened?.book.id === id) {
      if (at) { wanted.current = true; seek(at); start(); }
      else await resume();
      return;
    }
    void stop();
    const ticket = request.current;
    wanted.current = true;
    try {
      const next = await latestApi.current.open(id);
      if (ticket !== request.current) return;
      const place = at ?? audioPlace(next, next.book.progress);
      const pace = next.book.progress?.speed ?? lastSpeed();
      keeper.current = new PlaceKeeper(() => latestApi.current, id, next.book.progress,
        failed => setError(failed ? t("Your place could not be saved. VOLT keeps trying while you listen.") : ""));
      pending.current = place.seconds;
      pausedAt.current = Date.now();
      setPart(place.part);
      setSpeedState(pace);
      setOpened(next);
    } catch {
      if (ticket === request.current) setError(t("This audiobook could not be opened. Check the connection and try again."));
    }
  }, [resume, seek, start, stop]);

  /** The address of the files expires after some hours and when the server restarts. */
  async function recover() {
    const { opened } = current.current;
    if (!opened) return;
    if (recovering.current) {
      wanted.current = false;
      setError(t("This audiobook could not be played. Check the server connection and the file."));
      return;
    }
    recovering.current = true;
    pending.current = here().seconds;
    try {
      const next = await latestApi.current.open(opened.book.id);
      if (current.current.opened === opened) setOpened(next);
    } catch {
      recovering.current = false;
      wanted.current = false;
      setError(t("The connection to the server was lost. Press play to go on."));
    }
  }

  function loaded() {
    const node = audio.current!;
    node.defaultPlaybackRate = node.playbackRate = speed;
    if (pending.current !== null) node.currentTime = pending.current;
    pending.current = null;
    if (wanted.current) start();
  }

  function ended() {
    if (!opened) return;
    if (part + 1 < opened.parts.length) {
      if (sleep === "chapter") { wanted.current = false; setSleep(null); }
      pending.current = 0;
      setPart(part + 1);
    } else {
      wanted.current = false;
      void save(true);
    }
  }

  const url = opened?.parts[part]?.url;
  useEffect(() => {
    if (!url || !audio.current) return;
    audio.current.src = url;
    audio.current.load();
    // Opening the book again after a fault can give the same address, which must load anew.
  }, [url, opened]);

  useEffect(() => {
    if (!media.playing) return;
    const timer = window.setInterval(() => void save(), SAVE_EVERY_MS);
    return () => window.clearInterval(timer);
  }, [media.playing, save]);
  useEffect(() => {
    const leaving = () => void save();
    const hidden = () => { if (document.visibilityState === "hidden") void save(); };
    window.addEventListener("pagehide", leaving);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("pagehide", leaving);
      document.removeEventListener("visibilitychange", hidden);
      void save();
    };
  }, [save]);
  // Only one thing is heard at a time. Silent previews don't count.
  useEffect(() => {
    const other = (event: Event) => {
      if (event.target instanceof HTMLMediaElement && event.target !== audio.current && !event.target.muted) {
        wanted.current = false;
        audio.current?.pause();
      }
    };
    document.addEventListener("play", other, true);
    return () => document.removeEventListener("play", other, true);
  }, []);

  const place = { part, seconds: pending.current ?? media.position };
  const chapter = opened ? chapterAt(opened.chapters, place) : 0;
  const pauseForSleep = () => { wanted.current = false; audio.current?.pause(); setSleep(null); };
  const chapterBefore = useRef(chapter);
  useEffect(() => {
    const moved = chapterBefore.current !== chapter;
    chapterBefore.current = chapter;
    if (moved && sleep === "chapter" && media.playing) pauseForSleep();
  }, [chapter]);
  useEffect(() => {
    if (!sleep || sleep === "chapter") return;
    const timer = window.setTimeout(pauseForSleep, Math.max(0, sleep.at - Date.now()));
    return () => window.clearTimeout(timer);
  }, [sleep]);

  function goToChapter(index: number) {
    const target = opened?.chapters[index];
    if (!target) return;
    // Choosing a chapter is not the end of the one before.
    chapterBefore.current = index;
    seek({ part: target.part, seconds: target.startMs / 1000 });
  }
  const skip = (seconds: number) => { if (opened) seek(movedBy(opened.parts, here(), seconds, media.duration)); };
  function setSpeed(value: number) {
    setSpeedState(value);
    current.current.speed = value;
    try { localStorage.setItem(SPEED_KEY, String(value)); } catch { /* Only the default for the next book. */ }
    if (audio.current) audio.current.defaultPlaybackRate = audio.current.playbackRate = value;
    void save();
  }
  const toggle = () => {
    if (!audio.current?.paused) { wanted.current = false; audio.current?.pause(); return; }
    setError("");
    if (audio.current.error) { recovering.current = false; wanted.current = true; void recover(); return; }
    // Playing a finished book again starts at its beginning.
    if (atEnd()) { wanted.current = true; seek({ part: 0, seconds: 0 }); start(); return; }
    void resume();
  };

  const title = opened?.chapters[chapter]?.title;
  const track = useMemo(() => opened ? { id: opened.book.id, title: title ?? opened.book.title, artist: opened.book.author } as Track : undefined, [opened, title]);
  const album = useMemo(() => opened ? { id: opened.book.id, title: opened.book.title, artist: opened.book.author, artworkUrl: opened.book.coverUrl, tracks: [] } as Album : undefined, [opened]);
  useMusicMediaSession(audio, track, album, `${opened?.book.id}:${part}`, {
    onPrevious: chapter > 0 ? () => goToChapter(chapter - 1) : undefined,
    onNext: opened && chapter + 1 < opened.chapters.length ? () => goToChapter(chapter + 1) : undefined,
    onSkip: skip,
    onStop: () => void stop(),
  });

  return <Player.Provider value={{ opened, playing: media.playing, place, chapter, length: media.duration, speed, sleep, error, play, toggle, seek, skip, goToChapter, setSpeed, setSleep, stop, saves }}>
    {children}
    {opened && <audio ref={audio} preload="auto"
      onLoadedMetadata={loaded} onPlay={() => { wanted.current = true; onPlaying?.(); }} onPlaying={() => { recovering.current = false; }}
      onPause={() => { pausedAt.current = Date.now(); if (!audio.current?.ended) { wanted.current = false; void save(); } }}
      onEnded={ended} onError={() => { if (audio.current?.src) void recover(); }} />}
  </Player.Provider>;
}

export function SkipButton({ seconds }: { seconds: -15 | 30 }) {
  const { skip } = useAudiobookPlayer();
  return <span className="book-skip"><Action name={seconds < 0 ? t("Back 15 seconds") : t("Forward 30 seconds")} icon={seconds < 0 ? "rewind" : "forward"} onClick={() => skip(seconds)} />
    <span aria-hidden="true">{Math.abs(seconds)}</span></span>;
}

function PlayButton() {
  const { playing, toggle } = useAudiobookPlayer();
  return <Action name={playing ? t("Pause") : t("Play")} icon={playing ? "pause" : "play"} className="mt-play" onClick={toggle} />;
}

/** The small bar shown while the person is on another page. */
export function AudiobookBar({ hidden }: { hidden: boolean }) {
  const { opened, chapter, stop } = useAudiobookPlayer();
  if (!opened || hidden) return null;
  const { book } = opened;
  return <aside className="studio-transport mt-floating book-floating" aria-label={t("Audiobook player")}>
    <BookCover book={book} />
    <div className="mt-identity"><Link to={bookRoute(book.id)} aria-label={t("Open {title}", { title: book.title })}><strong>{book.title}</strong></Link><small>{opened.chapters[chapter]?.title}</small></div>
    <SkipButton seconds={-15} /><PlayButton />
    <Action name={t("Close audiobook")} icon="close" onClick={() => void stop()} />
  </aside>;
}

function remaining(opened: OpenedBook, place: AudioPlace, speed: number) {
  const total = opened.book.durationMs;
  if (!total) return null;
  const left = total * (1 - audioFraction(opened.parts, place));
  if (left < 30_000) return null;
  const time = hours(left / speed);
  return speed === 1 ? t("{time} left", { time }) : t("{time} left at {speed}×", { time, speed });
}

/** Every control, on the page of the book that is playing. */
export function AudiobookControls() {
  const { opened, place, chapter, length, speed, sleep, error, seek, goToChapter, setSpeed, setSleep, stop } = useAudiobookPlayer();
  const [, tick] = useState(0);
  const timed = sleep && sleep !== "chapter" ? sleep : null;
  useEffect(() => {
    if (!timed) return;
    const timer = window.setInterval(() => tick(value => value + 1), 15_000);
    return () => window.clearInterval(timer);
  }, [timed]);
  if (!opened) return null;
  const { start, end } = chapterSpan(opened, chapter, length);
  const span = end - start, at = Math.min(Math.max(0, place.seconds - start), span || Infinity);
  return <section className="studio-transport book-controls" aria-label={t("Audiobook player")}>
    <div className="book-now"><small>{t("Chapter {number} of {count}", { number: chapter + 1, count: opened.chapters.length })}</small><strong>{opened.chapters[chapter]?.title}</strong>
      <small>{remaining(opened, place, speed)}</small></div>
    <div className="mt-timeline"><time>{clock(at)}</time>
      <input type="range" aria-label={t("Place in chapter")} aria-valuetext={t("{time} of {total}", { time: clock(at), total: clock(span) })} min={0} max={span || 1} step="any" value={at} disabled={!span}
        onChange={event => seek({ part: place.part, seconds: start + Number(event.target.value) })} />
      <time>−{clock(span - at)}</time></div>
    <div className="mt-controls">
      <Action name={t("Previous chapter")} icon="previous" onClick={() => goToChapter(at > 5 || chapter === 0 ? chapter : chapter - 1)} />
      <SkipButton seconds={-15} /><PlayButton /><SkipButton seconds={30} />
      <Action name={t("Next chapter")} icon="next" disabled={chapter + 1 >= opened.chapters.length} onClick={() => goToChapter(chapter + 1)} />
    </div>
    <div className="book-options">
      <label>{t("Speed")}<select value={speed} onChange={event => setSpeed(Number(event.target.value))}>
        {[...new Set([...SPEEDS, speed])].sort((a, b) => a - b).map(value => <option key={value} value={value}>{value}×</option>)}</select></label>
      <label>{t("Sleep timer")}<select value={timed ? "timed" : sleep ? "chapter" : ""} onChange={event => {
        const { value } = event.target;
        setSleep(value === "chapter" ? "chapter" : value ? { at: Date.now() + Number(value) * 60_000 } : null);
      }}>
        <option value="">{t("Off")}</option>
        {timed && <option value="timed" disabled>{t("{minutes} min left", { minutes: Math.max(1, Math.ceil((timed.at - Date.now()) / 60_000)) })}</option>}
        {SLEEP_MINUTES.map(value => <option key={value} value={value}>{t("{count} minutes", { count: value })}</option>)}
        <option value="chapter">{t("End of chapter")}</option></select></label>
      <Action name={t("Close audiobook")} icon="close" onClick={() => void stop()} />
    </div>
    {error && <p role="alert">{error}</p>}
  </section>;
}
