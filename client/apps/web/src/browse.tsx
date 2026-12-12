import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { playerTitleRoute, type PlayerTitleCard } from "@volt/web-foundation";
import { televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";

export function BrowseIcon({ name }: { name: "home" | "discover" | "library" | "heart" | "settings" | "search" | "movies" | "shows" | "anime" | "collections" | "server" | "music" | "games" | "live" }) {
  const paths = {
    home: "M3 10 12 3l9 7-2 0v11h-5v-7h-4v7H5V10Z",
    discover: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM16 8l-3 5-5 3 3-5Z",
    library: "M4 5h16v16H4ZM8 2v6m8-6v6M4 11h16M8 15h2m4 0h2m-8 3h2",
    heart: "M12 21 3.5 12.5C-2 6 6 0 12 6c6-6 14 0 8.5 6.5Z",
    settings: "m9 3 1-2h4l1 2 2 1 2-1 2 3-1 2v3l2 2-2 3-2-1-2 2v3h-4l-1-3-2-1-2 1-2-3 1-2V9L1 7l2-3 2 1 2-1ZM15 11a3 3 0 1 0-6 0 3 3 0 0 0 6 0Z",
    music: "M9 17V5l11-2v12m-11 2c0 4-6 5-6 2 0-3 6-5 6-2Zm11-2c0 4-6 5-6 2 0-3 6-5 6-2Z",
    movies: "M3 8h18v13H3z M3 8l-1-4 18-3 1 4z M7 3l3 3m3-4 3 3",
    shows: "M2 4h20v14H2z M8 22h8m-4-4v4",
    anime: "m12 2 3 6 7 2-5 5 1 7-6-3-6 3 1-7-5-5 7-2z",
    collections: "M3 4h7l2 3h9v13H3z",
    server: "M3 3h18v7H3z M3 14h18v7H3z M6 6h1m-1 11h1",
    live: "M2 6h20v15H2z M8 1l4 5 4-5m-6 9 5 3-5 3z",
    games: "M6 8h12a4 4 0 0 1 4 4v3a3 3 0 0 1-5.4 1.8L15 15H9l-1.6 1.8A3 3 0 0 1 2 15v-3a4 4 0 0 1 4-4Z M7 11v3m-1.5-1.5h3M15.5 12h.01M17.5 13.5h.01",
    search: "M21 21l-5-5M18 10a8 8 0 1 0-16 0 8 8 0 0 0 16 0Z",
  };
  return <svg data-icon={name} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={paths[name]} /></svg>;
}

/** A missing or failed image keeps its space and an accessible title nearby. */
export function BrowseArtwork({ url, mobileUrl, title, eager = false }: {
  url?: string | null; mobileUrl?: string | null; title: string; eager?: boolean;
}) {
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  // Use the image provider's existing thumbnail variants, without changing stored metadata.
  const artworkUrl = url?.replace(/^https:\/\/image\.tmdb\.org\/t\/p\/original\//,
    `https://image.tmdb.org/t/p/${eager ? "w1280" : "w500"}/`);
  let hash = 0;
  for (const char of title) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return <div className="browse-artwork" style={{ backgroundColor: `hsl(${hash % 360} 22% 18%)` }}>
    {(url || mobileUrl) && failedUrl !== (url ?? mobileUrl) ? <picture>
      {mobileUrl && <source media="(max-width: 700px)" srcSet={mobileUrl} />}
      <img src={artworkUrl ?? mobileUrl ?? undefined} alt="" loading={eager ? "eager" : "lazy"}
        decoding="async" onError={() => setFailedUrl(url ?? mobileUrl ?? null)} /></picture> :
      <span className="artwork-monogram" aria-hidden="true">{title.slice(0, 1)}</span>}
  </div>;
}

export function BrowseTitle({ item, librarySlug, selected, onSelect, portrait = false }: {
  item: PlayerTitleCard; librarySlug: string; selected?: boolean; portrait?: boolean;
  onSelect?: (element: HTMLElement) => void;
}) {
  return <Link className={`browse-title${selected ? " is-selected" : ""}`} to={playerTitleRoute(librarySlug, item.titleSlug)}
    aria-expanded={onSelect ? !!selected : undefined}
    {...televisionPlayAttributes(televisionPlayTarget(item))}
    onClick={(event) => {
      if (onSelect && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey) {
        event.preventDefault(); onSelect(event.currentTarget);
      }
    }}>
    <BrowseArtwork url={portrait ? item.posterUrl ?? item.backdropUrl : item.backdropUrl ?? item.posterUrl} title={item.title} />
    {item.userData?.played === false && <span className="unwatched-marker" aria-label="Unwatched" title="Unwatched" />}
    <div className="browse-caption">
      <strong>{item.title}</strong>
      <span>{item.subtitle ?? (item.kind === "SERIES" ? "Series" : "Movie")}</span>
      {item.summary ? <p className="browse-synopsis">{item.summary}</p> : null}
    </div>
  </Link>;
}

/** Edge controls follow the artwork, including portrait cards and season tiles. */
export function ShelfRail({ label, children, className = "browse-shelf-items", role }: {
  label: string; children: ReactNode; className?: string; role?: "tablist" | "group";
}) {
  const rail = useRef<HTMLDivElement>(null);
  const [controls, setControls] = useState({ previous: false, next: false, top: 0 });
  useLayoutEffect(() => {
    const node = rail.current;
    if (!node) return;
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
  }, [children]);
  function page(direction: number) {
    const node = rail.current;
    if (!node) return;
    node.scrollBy({ left: direction * node.clientWidth * 0.8,
      behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth" });
  }
  return <div className="shelf-rail">
    <div ref={rail} className={className} role={role} aria-label={role ? label : undefined} aria-orientation={role === "tablist" ? "horizontal" : undefined}>{children}</div>
    <button className="shelf-arrow shelf-arrow-previous" type="button" aria-label={`Previous in ${label}`}
      hidden={!controls.previous && !controls.next} aria-disabled={!controls.previous} tabIndex={controls.previous ? 0 : -1}
      style={{ top: controls.top }} onClick={() => controls.previous && page(-1)}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m14 5-7 7 7 7" /></svg>
    </button>
    <button className="shelf-arrow shelf-arrow-next" type="button" aria-label={`Next in ${label}`}
      hidden={!controls.previous && !controls.next} aria-disabled={!controls.next} tabIndex={controls.next ? 0 : -1}
      style={{ top: controls.top }} onClick={() => controls.next && page(1)}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m10 5 7 7-7 7" /></svg>
    </button>
  </div>;
}

/** Buttons, trackpad, touch and keyboard focus all reach every item. */
export function BrowseShelf({ title, children, action, expanded = false }: { title: string; children: ReactNode; action?: ReactNode; expanded?: boolean }) {
  return <section className="browse-shelf" aria-label={title}>
    <div className="shelf-heading"><h3>{title}</h3>{action}</div>
    {expanded ? <div className="catalog-grid">{children}</div> : <ShelfRail label={title}>{children}</ShelfRail>}
  </section>;
}

