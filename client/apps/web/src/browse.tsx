import { CARD_DETAILS_HINT } from "./card-remote";
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate } from "react-router-dom";
import { playerTitleRoute, type PlayerTitleCard, locale, t } from "@volt/web-foundation";
import { televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";
import { isTelevision } from "./device";
import { resolveTitlePlayback, titlePlayback } from "./tv-browse-playback";
import type { VoltRuntimeLike } from "./runtime/module";

export function BrowseIcon({ name }: { name: "home" | "discover" | "library" | "heart" | "settings" | "search" | "movies" | "shows" | "anime" | "collections" | "server" | "music" | "books" | "live" | "youtube" | "download" | "bell" }) {
  const paths = {
    home: "M3 10 12 3l9 7-2 0v11h-5v-7h-4v7H5V10Z",
    discover: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM16 8l-3 5-5 3 3-5Z",
    library: "M4 4h4v16H4Zm6 0h4v16h-4Zm5 1.3 3.9-1 4 15.4-3.9 1Z",
    heart: "M12 21 3.5 12.5C-2 6 6 0 12 6c6-6 14 0 8.5 6.5Z",
    settings: "m9 3 1-2h4l1 2 2 1 2-1 2 3-1 2v3l2 2-2 3-2-1-2 2v3h-4l-1-3-2-1-2 1-2-3 1-2V9L1 7l2-3 2 1 2-1ZM15 11a3 3 0 1 0-6 0 3 3 0 0 0 6 0Z",
    books: "M12 6c-2-2-5-2-9-2v14c4 0 7 0 9 2 2-2 5-2 9-2V4c-4 0-7 0-9 2Zm0 0v14",
    music: "M9 17V5l11-2v12m-11 2c0 4-6 5-6 2 0-3 6-5 6-2Zm11-2c0 4-6 5-6 2 0-3 6-5 6-2Z",
    movies: "M3 8h18v13H3z M3 8l-1-4 18-3 1 4z M7 3l3 3m3-4 3 3",
    shows: "M2 4h20v14H2z M8 22h8m-4-4v4",
    anime: "m12 2 3 6 7 2-5 5 1 7-6-3-6 3 1-7-5-5 7-2z",
    collections: "M3 4h7l2 3h9v13H3z",
    server: "M3 3h18v7H3z M3 14h18v7H3z M6 6h1m-1 11h1",
    live: "M2 6h20v15H2z M8 1l4 5 4-5m-6 9 5 3-5 3z",
    youtube: "M2.5 8.5c0-2.5 1.2-3.5 3.5-3.6 4-.3 8-.3 12 0 2.3.1 3.5 1.1 3.5 3.6v7c0 2.5-1.2 3.5-3.5 3.6-4 .3-8 .3-12 0-2.3-.1-3.5-1.1-3.5-3.6Z M10 9v6l5-3Z",
    download: "M12 3v12m0 0-5-5m5 5 5-5M4 20h16",
    bell: "M6 9a6 6 0 0 1 12 0c0 6 2.5 7.5 2.5 7.5h-17S6 15 6 9Z M10 20a2.2 2.2 0 0 0 4 0",
    search: "M21 21l-5-5M18 10a8 8 0 1 0-16 0 8 8 0 0 0 16 0Z",
  };
  return <svg data-icon={name} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={paths[name]} /></svg>;
}

export const ArtworkAccessToken = createContext<string | null>(null);

/** Local artwork needs the viewer's token, so it is fetched into a blob URL. */
export function useArtworkUrl(url: string | null | undefined, token: string | null) {
  const localUrl = url?.startsWith("/artwork/local/") ? url : null;
  const [localImage, setLocalImage] = useState<{ path: string; token: string; src: string } | null>(null);
  useEffect(() => {
    if (!localUrl || !token) return;
    const controller = new AbortController();
    let objectUrl: string | undefined;
    void (async () => {
      try {
        const response = await fetch(localUrl, {
          headers: { authorization: `Bearer ${token}` },
          redirect: "error",
          signal: controller.signal,
        });
        if (!response.ok) return;
        const image = await response.blob();
        if (!controller.signal.aborted) {
          objectUrl = URL.createObjectURL(image);
          setLocalImage({ path: localUrl, token, src: objectUrl });
        }
      } catch {
        // Keep the artwork placeholder when the image is unavailable.
      }
    })();
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [localUrl, token]);
  if (!localUrl) return url;
  return localImage?.path === localUrl && localImage.token === token ? localImage.src : undefined;
}

/** "15 Jun 2025" for a YYYY-MM-DD upload date, read as a calendar day (no time zone shift). */
export function formatReleaseDate(date: string | null | undefined) {
  const match = date?.match(/^(\d{4})-(\d{2})-(\d{2})/);
  if (!match) return null;
  const day = new Date(Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])));
  return day.toLocaleDateString(locale(), { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
}

/** A missing or failed image keeps its space and an accessible title nearby. */
export function BrowseArtwork({ url, mobileUrl, title, eager = false }: {
  url?: string | null; mobileUrl?: string | null; title: string; eager?: boolean;
}) {
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  const token = useContext(ArtworkAccessToken);
  const imageUrl = useArtworkUrl(url, token);
  const mobileImageUrl = useArtworkUrl(mobileUrl === url ? null : mobileUrl, token);
  // Use the image provider's existing thumbnail variants, without changing stored metadata.
  const artworkUrl = imageUrl?.replace(/^https:\/\/image\.tmdb\.org\/t\/p\/original\//,
    `https://image.tmdb.org/t/p/${eager ? "w1280" : "w500"}/`);
  const sourceUrl = artworkUrl ?? mobileImageUrl;
  let hash = 0;
  for (const char of title) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return <div className="browse-artwork" style={{ backgroundColor: `hsl(${hash % 360} 22% 18%)` }}>
    {sourceUrl && failedUrl !== sourceUrl ? <picture>
      {mobileImageUrl && <source media="(max-width: 700px)" srcSet={mobileImageUrl} />}
      <img src={sourceUrl} alt="" loading={eager ? "eager" : "lazy"}
        decoding="async" onError={() => setFailedUrl(sourceUrl)} /></picture> :
      <span className="artwork-monogram" aria-hidden="true">{title.slice(0, 1)}</span>}
  </div>;
}

export function BrowseTitle({ item, librarySlug, selected, onSelect, portrait = false, runtime, onPlay }: {
  item: PlayerTitleCard; librarySlug: string; selected?: boolean; portrait?: boolean;
  onSelect?: (element: HTMLElement) => void;
  runtime: VoltRuntimeLike; onPlay: (ref: string, resume: boolean) => void;
}) {
  const television = isTelevision(navigator.userAgent);
  const navigate = useNavigate();
  const pending = useRef(false);
  useEffect(() => () => { pending.current = false; }, []);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState(false);
  const to = playerTitleRoute(librarySlug, item.titleSlug);
  const playback = titlePlayback(item);
  const card = <>
    <BrowseArtwork url={portrait ? item.posterUrl ?? item.backdropUrl : item.backdropUrl ?? item.posterUrl} title={item.title} />
    {item.userData?.played === false && <span className="unwatched-marker" aria-label={t("Unwatched")} title={t("Unwatched")} />}
    <div className="browse-caption">
      <strong>{item.title}</strong>
      <span>{[item.subtitle ?? (item.kind === "SERIES" ? t("Series") : t("Movie")), formatReleaseDate(item.releaseDate)].filter(Boolean).join(" · ")}</span>
      {item.summary ? <p className="browse-synopsis">{item.summary}</p> : null}
    </div>
  </>;
  async function play() {
    if (pending.current) return;
    if (playback) { onPlay(playback.ref, playback.resume); return; }
    pending.current = true;
    setOpening(true); setError(false);
    try {
      const source = await resolveTitlePlayback(runtime, librarySlug, item.titleSlug);
      if (!pending.current) return;
      if (source) onPlay(source.ref, source.resume);
      else navigate(to);
    } catch { if (pending.current) setError(true); }
    finally { if (pending.current) { pending.current = false; setOpening(false); } }
  }
  if (television) return <article className={`tv-browse-card${portrait ? " tv-browse-portrait" : ""}`} data-browse-card>
    <button type="button" className="browse-title" data-browse-primary data-browse-item={item.titleRef} aria-busy={opening}
      aria-label={playback?.resume ? t("Resume {title}", { title: item.title }) : t("Play {title}", { title: item.title })} aria-description={t(CARD_DETAILS_HINT)} onClick={() => void play()}>{card}</button>
    <Link className="tv-card-details" to={to} data-browse-details data-browse-item={`${item.titleRef}:details`}
      aria-label={t("Details for {title}", { title: item.title })}>{t(CARD_DETAILS_HINT)}</Link>
    {error && <p className="tv-card-error" role="alert">{t("Playback couldn’t start. Try again.")}</p>}
  </article>;
  return <Link className={`browse-title${selected ? " is-selected" : ""}`} to={to}
    aria-expanded={onSelect ? !!selected : undefined}
    onClick={event => {
      if (onSelect && event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey) {
        event.preventDefault(); onSelect(event.currentTarget);
      }
    }}>{card}</Link>;
}

/** Edge controls follow the artwork, including portrait cards and season tiles. */
export function ShelfRail({ label, children, className = "browse-shelf-items", role }: {
  label: string; children: ReactNode; className?: string; role?: "tablist" | "group";
}) {
  const television = isTelevision(navigator.userAgent);
  const rail = useRef<HTMLDivElement>(null);
  const [controls, setControls] = useState({ previous: false, next: false, top: 0 });
  useLayoutEffect(() => {
    const node = rail.current;
    if (television || !node) return;
    const artwork = node.querySelector<HTMLElement>(".browse-artwork, .season-poster-image, .category-tile");
    const measure = () => {
      const box = artwork?.getBoundingClientRect();
      const next = {
        previous: node.scrollLeft > 1,
        next: node.scrollLeft + node.clientWidth < node.scrollWidth - 1,
        top: box ? box.top - node.getBoundingClientRect().top + box.height / 2 : node.clientHeight / 2,
      };
      setControls(current => current.previous === next.previous && current.next === next.next && current.top === next.top ? current : next);
    };
    measure();
    node.addEventListener("scroll", measure, { passive: true });
    window.addEventListener("resize", measure);
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(node);
    if (artwork) observer?.observe(artwork);
    return () => { node.removeEventListener("scroll", measure); window.removeEventListener("resize", measure); observer?.disconnect(); };
  }, [children, television]);
  function page(direction: number) {
    const node = rail.current;
    if (!node) return;
    node.scrollBy({ left: direction * node.clientWidth * 0.8,
      behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth" });
  }
  return <div className="shelf-rail">
    <div ref={rail} data-browse-rail={label} className={className} role={role} aria-label={role ? label : undefined} aria-orientation={role === "tablist" ? "horizontal" : undefined}>{children}</div>
    {!television && <><button className="shelf-arrow shelf-arrow-previous" type="button" aria-label={t("Previous in {label}", { label })}
      hidden={!controls.previous && !controls.next} aria-disabled={!controls.previous} tabIndex={controls.previous ? 0 : -1}
      style={{ top: controls.top }} onClick={() => controls.previous && page(-1)}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m14 5-7 7 7 7" /></svg>
    </button>
    <button className="shelf-arrow shelf-arrow-next" type="button" aria-label={t("Next in {label}", { label })}
      hidden={!controls.previous && !controls.next} aria-disabled={!controls.next} tabIndex={controls.next ? 0 : -1}
      style={{ top: controls.top }} onClick={() => controls.next && page(1)}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m10 5 7 7-7 7" /></svg>
    </button></>}
  </div>;
}

/** Buttons, trackpad, touch and keyboard focus all reach every item. */
export function BrowseShelf({ title, children, action, expanded = false }: { title: string; children: ReactNode; action?: ReactNode; expanded?: boolean }) {
  return <section className="browse-shelf" aria-label={title}>
    <div className="shelf-heading"><h3>{title}</h3>{action}</div>
    {expanded ? <div className="catalog-grid">{children}</div> : <ShelfRail label={title}>{children}</ShelfRail>}
  </section>;
}

