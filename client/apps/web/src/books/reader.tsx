import { lazy, Suspense, useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { t } from "@volt/web-foundation";
import { isTelevision } from "../device";
import { usePageTitle } from "../page-title";
import { useBooksApi, type BookContentsEntry, type BookProgress, type OpenedBook, type Place } from "./api";
import { EpubPages } from "./epub-pages";
import { themeColors, type Appearance } from "./epub-layout";
import { ComicPages } from "./picture-pages";
import { bookRoute, PlaceKeeper } from "./place";
import "./books.css";

const PdfPages = lazy(() => import("./pdf-pages"));

export type PageCommands = {
  next: () => void; previous: () => void;
  goToFraction: (fraction: number) => void; goToContents: (index: number) => void; goToProgress: (progress: BookProgress) => void;
  /** Follows a link in the text at this point of the window. False when there is none. */
  follow: (x: number, y: number) => boolean;
};
export type PagesProps = {
  opened: OpenedBook; progress: BookProgress | null;
  /** `moved` is false while the book opens or is laid out again: nothing new to save. */
  onPlace: (place: Place & { label?: string }, moved: boolean) => void;
  onError: () => void;
  /** Asked for a page before the first or after the last. */
  onEdge: (direction: 1 | -1) => void;
  commands: RefObject<PageCommands | null>;
};

const APPEARANCE_KEY = "volt.reader.appearance";
const SIZES = [80, 90, 100, 110, 125, 140, 160, 180, 200];
const ZOOMS = [1, 1.25, 1.5, 2, 3];
const SAVE_AFTER_MS = 800;
/** Leaving waits this long for the last page to be saved. */
const LEAVE_AFTER_MS = 1500;
const SWIPE = 45;

function savedAppearance(): Appearance {
  try {
    const value = JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? "null") as Partial<Appearance> | null;
    if (value && SIZES.includes(value.size!) && ["dark", "sepia", "light"].includes(value.theme!)) return value as Appearance;
  } catch { /* Use the default. */ }
  return { size: 110, theme: "dark" };
}

export function BookReader({ accessToken }: { accessToken: string | null }) {
  const { bookId = "" } = useParams();
  const api = useBooksApi(accessToken);
  const latestApi = useRef(api);
  latestApi.current = api;
  const navigate = useNavigate();
  const location = useLocation();
  const startAt = useRef((location.state as { contents?: number } | null)?.contents);
  const cameFromPage = useRef(location.key !== "default");
  const [opened, setOpened] = useState<OpenedBook | null>(null);
  const [failed, setFailed] = useState(false);
  const [unsaved, setUnsaved] = useState(false);
  const [place, setPlace] = useState<Place & { label?: string }>({ locator: "", fraction: 0, finished: false });
  const [appearance, setAppearance] = useState(savedAppearance);
  const [zoom, setZoom] = useState(1);
  const [contents, setContents] = useState<BookContentsEntry[]>([]);
  const [panel, setPanel] = useState<"contents" | "appearance" | null>(null);
  const [bars, setBars] = useState(true);
  const [notice, setNotice] = useState("");
  const commands = useRef<PageCommands>(null);
  const keeper = useRef<PlaceKeeper | null>(null);
  const waiting = useRef<{ place: Place; timer: number } | null>(null);
  const root = useRef<HTMLElement>(null);
  usePageTitle(opened?.book.title ?? t("Books"));

  useEffect(() => {
    let active = true;
    setFailed(false);
    latestApi.current.open(bookId).then(next => {
      if (!active) return;
      if (next.book.format === "AUDIO" || isTelevision(navigator.userAgent)) { navigate(bookRoute(bookId), { replace: true }); return; }
      keeper.current = new PlaceKeeper(() => latestApi.current, bookId, next.book.progress, setUnsaved);
      setContents(next.contents);
      setOpened(next);
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [bookId]);

  const flush = useCallback((): Promise<void> => {
    const last = waiting.current;
    if (!last) return Promise.resolve();
    window.clearTimeout(last.timer);
    waiting.current = null;
    return keeper.current?.save(last.place) ?? Promise.resolve();
  }, []);

  const started = useRef(false);
  const onPlace = useCallback(({ label, ...next }: Place & { label?: string }, moved: boolean) => {
    setPlace({ ...next, label });
    if (!started.current) {
      started.current = true;
      if (startAt.current !== undefined) window.setTimeout(() => commands.current?.goToContents(startAt.current!));
    }
    if (!moved) return;
    setNotice("");
    window.clearTimeout(waiting.current?.timer);
    waiting.current = { place: next, timer: window.setTimeout(() => void flush(), SAVE_AFTER_MS) };
  }, [flush]);

  // Leaving saves at once; coming back continues where another device went on.
  useEffect(() => {
    const changed = async () => {
      if (document.visibilityState === "hidden") { void flush(); return; }
      await flush();
      const newer = await keeper.current?.newer();
      if (newer && !newer.finished && document.visibilityState === "visible") {
        commands.current?.goToProgress(newer);
        setNotice(t("Moved to where you were on your other device."));
      }
    };
    const leaving = () => void flush();
    const visibility = () => void changed();
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("pagehide", leaving);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("pagehide", leaving);
      void flush();
    };
  }, [flush]);

  const close = useCallback(() => {
    void Promise.race([flush(), new Promise(done => window.setTimeout(done, LEAVE_AFTER_MS))])
      .then(() => cameFromPage.current ? navigate(-1) : navigate(bookRoute(bookId), { replace: true }));
  }, [bookId, flush, navigate]);

  useEffect(() => {
    root.current?.focus();
    const key = (event: KeyboardEvent) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const field = event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement;
      if (event.key === "Escape") { event.preventDefault(); if (panel) setPanel(null); else close(); return; }
      if (field || panel) return;
      const button = event.target instanceof HTMLButtonElement;
      if (["ArrowRight", "PageDown"].includes(event.key) || event.key === " " && !event.shiftKey && !button) { event.preventDefault(); commands.current?.next(); }
      else if (["ArrowLeft", "PageUp"].includes(event.key) || event.key === " " && !button) { event.preventDefault(); commands.current?.previous(); }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [close, panel]);

  function changeAppearance(next: Partial<Appearance>) {
    const value = { ...appearance, ...next };
    setAppearance(value);
    try { localStorage.setItem(APPEARANCE_KEY, JSON.stringify(value)); } catch { /* It lasts until the page closes. */ }
  }

  const press = useRef<{ x: number; y: number } | null>(null);
  function released(event: React.PointerEvent) {
    const from = press.current;
    press.current = null;
    // A page that is zoomed in moves under the finger instead.
    if (!from || zoom > 1) return;
    const x = event.clientX - from.x, y = event.clientY - from.y;
    if (Math.abs(x) > SWIPE && Math.abs(x) > Math.abs(y) * 1.5) { if (x < 0) commands.current?.next(); else commands.current?.previous(); return; }
    if (Math.abs(x) > 10 || Math.abs(y) > 10) return;
    if (panel) { setPanel(null); return; }
    if (commands.current?.follow(event.clientX, event.clientY)) return;
    const box = event.currentTarget.getBoundingClientRect(), side = (event.clientX - box.left) / box.width;
    if (side < 0.3) commands.current?.previous();
    else if (side > 0.7) commands.current?.next();
    else setBars(value => !value);
  }

  const format = opened?.book.format;
  const steps = format === "EPUB" ? SIZES : ZOOMS, value = format === "EPUB" ? appearance.size : zoom;
  const resize = (direction: 1 | -1) => {
    const next = steps[steps.indexOf(value) + direction];
    if (format === "EPUB") changeAppearance({ size: next }); else setZoom(next);
  };
  const props = opened && { opened, progress: opened.book.progress, onPlace, commands, onError: () => setFailed(true),
    onEdge: (direction: 1 | -1) => setNotice(direction > 0 ? t("You’ve reached the end.") : t("This is the first page.")) };
  const paper = format === "EPUB" ? themeColors(appearance.theme) : themeColors("dark");
  return <section className="book-reader" ref={root} tabIndex={-1} aria-label={opened ? t("Reading {title}", { title: opened.book.title }) : t("Reader")} data-bars={bars}
    style={{ background: paper[0], color: paper[1] }}>
    <header>
      <button onClick={close} aria-label={t("Close book")}>‹ <span>{t("Close")}</span></button>
      <strong>{opened?.book.title}</strong>
      {contents.length > 0 && <button aria-expanded={panel === "contents"} onClick={() => setPanel(panel === "contents" ? null : "contents")}>{t("Contents")}</button>}
      {opened && format !== "COMIC" && <button aria-expanded={panel === "appearance"} aria-label={format === "EPUB" ? t("Text size and colours") : t("Zoom")} onClick={() => setPanel(panel === "appearance" ? null : "appearance")}>Aa</button>}
    </header>
    <div className="reader-stage" onPointerDown={event => { press.current = { x: event.clientX, y: event.clientY }; }} onPointerUp={released} onPointerCancel={() => { press.current = null; }}>
      {failed ? <div className="reader-message" role="alert"><p>{t("This book couldn’t be shown. The file may be damaged, protected or moved.")}</p></div>
        : !props ? <div className="reader-message" role="status"><p>{t("Opening…")}</p></div>
        : format === "EPUB" ? <><EpubPages {...props} appearance={appearance} /><div className="reader-glass" /></>
        : format === "COMIC" ? <ComicPages {...props} />
        : <Suspense fallback={<div className="reader-message" role="status"><p>{t("Opening…")}</p></div>}><PdfPages {...props} zoom={zoom} onContents={setContents} /></Suspense>}
    </div>
    {panel === "contents" && <nav className="reader-panel" aria-label={t("Contents")}><ol>{contents.map((entry, index) =>
      <li key={index} style={{ paddingInlineStart: `${entry.depth}rem` }}><button onClick={() => { setPanel(null); commands.current?.goToContents(index); }}>{entry.title}</button></li>)}</ol></nav>}
    {panel === "appearance" && <div className="reader-panel reader-look" role="group" aria-label={format === "EPUB" ? t("Text size and colours") : t("Zoom")}>
      <div><button aria-label={t("Smaller")} disabled={value === steps[0]} onClick={() => resize(-1)}>A−</button><output>{format === "EPUB" ? value : Math.round(value * 100)}%</output>
        <button aria-label={t("Larger")} disabled={value === steps[steps.length - 1]} onClick={() => resize(1)}>A+</button></div>
      {format === "EPUB" && <div>{(["dark", "sepia", "light"] as const).map(theme => <button key={theme} aria-pressed={appearance.theme === theme}
        style={{ background: themeColors(theme)[0], color: themeColors(theme)[1] }} onClick={() => changeAppearance({ theme })}>{{ dark: t("Dark"), sepia: t("Sepia"), light: t("Light") }[theme]}</button>)}</div>}
    </div>}
    {(notice || unsaved) && <p className="reader-notice" role="status">{unsaved ? t("Your page could not be saved. Check the connection.") : notice}</p>}
    <footer>
      <button aria-label={t("Previous page")} onClick={() => commands.current?.previous()}>‹</button>
      <input type="range" aria-label={t("Place in book")} aria-valuetext={place.label ?? `${Math.round(place.fraction * 100)}%`} min={0} max={1} step={0.001} value={place.fraction}
        onChange={event => commands.current?.goToFraction(Number(event.target.value))} />
      <span>{place.label ?? `${Math.round(place.fraction * 100)}%`}</span>
      <button aria-label={t("Next page")} onClick={() => commands.current?.next()}>›</button>
    </footer>
  </section>;
}
