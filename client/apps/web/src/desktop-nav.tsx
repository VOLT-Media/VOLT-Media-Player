import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { foldText, playerTitleRoute, type PlayerLibrary, type PlayerTitleCard, plural, t } from "@volt/web-foundation";
import { BrowseArtwork, BrowseIcon } from "./browse";
import type { VoltRuntimeLike } from "./runtime/module";
import { useHistoryTrail } from "./browse-history";
import { isTelevision } from "./device";
import { findPeople, personRoute, titleCountLabel } from "./people";
import "./desktop-nav.css";

type IconName = Parameters<typeof BrowseIcon>[0]["name"];

export type MainNavItem = {
  key: string;
  to: string;
  label: string;
  icon: IconName;
  current: boolean;
  /** Shortcuts that only some layouts show (TV menu, tablet rail). Keeps the `sidebar-extra` class. */
  extra?: boolean;
  /** Full page navigation outside the player, such as server administration. */
  external?: boolean;
};

const DISCOVER_ROUTE = "/player/discover";

function NavItemLink({ item, measuring = false }: { item: MainNavItem; measuring?: boolean }) {
  const className = `nav-link${item.extra ? " sidebar-extra" : ""}${item.current ? " current" : ""}`;
  const icon = item.extra ? <BrowseIcon name={item.icon} /> : <span className="sidebar-symbol"><BrowseIcon name={item.icon} /></span>;
  const shared = { className, "aria-current": item.current ? ("page" as const) : undefined, tabIndex: measuring ? -1 : undefined, "data-key": measuring ? item.key : undefined };
  return item.external
    ? <a href={item.to} {...shared}>{icon}{item.label}</a>
    : <Link to={item.to} {...shared}>{icon}{item.label}</Link>;
}

function Chevron({ direction }: { direction: "down" | "left" | "right" }) {
  const d = direction === "down" ? "m6 9 6 6 6-6" : direction === "left" ? "m15 5-7 7 7 7" : "m9 5 7 7-7 7";
  return <svg className="nav-chevron" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={d} /></svg>;
}

/**
 * The main links. In a horizontal bar, links that would be clipped move into a
 * More menu instead of scrolling out of sight. Vertical and hidden layouts
 * (TV menu, tablet rail, phones) always show every link.
 */
export function MainNavigation({ items }: { items: MainNavItem[] }) {
  const navRef = useRef<HTMLElement>(null);
  const measureRef = useRef<HTMLDivElement>(null);
  const moreRef = useRef<HTMLDetailsElement>(null);
  const location = useLocation();
  const [overflowKeys, setOverflowKeys] = useState<string[]>([]);
  const measuring = !isTelevision(navigator.userAgent) && typeof ResizeObserver !== "undefined";
  const signature = items.map(item => `${item.key}:${item.label}`).join("|");

  useLayoutEffect(() => {
    const nav = navRef.current, measure = measureRef.current;
    if (!measuring || !nav || !measure) return;
    let frame = 0;
    const fit = () => {
      const style = getComputedStyle(nav);
      const links = Array.from(measure.querySelectorAll<HTMLElement>("[data-key]"));
      const more = measure.querySelector<HTMLElement>(".nav-more-measure");
      const available = nav.clientWidth - parseFloat(style.paddingLeft || "0") - parseFloat(style.paddingRight || "0");
      if (style.display === "none" || style.flexDirection.startsWith("column") || available <= 0) {
        setOverflowKeys(current => current.length ? [] : current);
        return;
      }
      const gap = parseFloat(style.columnGap) || 0;
      const shown = links.filter(link => link.offsetWidth > 0);
      const total = shown.reduce((sum, link) => sum + link.offsetWidth, 0) + gap * Math.max(0, shown.length - 1);
      let next: string[] = [];
      if (total > available + 0.5) {
        const room = available - (more?.offsetWidth ?? 0) - gap;
        // The current page always keeps its place in the bar; links after it
        // in priority order give way first.
        const current = shown.find(link => link.getAttribute("aria-current") === "page");
        const candidates = current ? [current, ...shown.filter(link => link !== current)] : shown;
        const kept = new Set<HTMLElement>();
        let used = 0;
        for (const link of candidates) {
          const width = link.offsetWidth + (kept.size ? gap : 0);
          if (used + width > room) { if (link === current) continue; break; }
          used += width; kept.add(link);
        }
        next = shown.filter(link => !kept.has(link)).map(link => link.dataset.key ?? "");
      }
      setOverflowKeys(current => current.join("|") === next.join("|") ? current : next);
    };
    const schedule = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(fit); };
    fit();
    const observer = new ResizeObserver(schedule);
    observer.observe(nav);
    void document.fonts?.ready.then(schedule);
    return () => { cancelAnimationFrame(frame); observer.disconnect(); };
  }, [measuring, signature]);

  // Close the menu after navigating, on an outside press, or with Escape.
  useEffect(() => { if (moreRef.current) moreRef.current.open = false; }, [location.pathname, location.search]);
  useEffect(() => {
    const close = (event: PointerEvent) => {
      const menu = moreRef.current;
      if (menu?.open && event.target instanceof Node && !menu.contains(event.target)) menu.open = false;
    };
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, []);

  const overflow = items.filter(item => overflowKeys.includes(item.key));
  const inBar = items.filter(item => !overflowKeys.includes(item.key));
  const overflowCurrent = overflow.some(item => item.current);

  return (
    <>
      <nav ref={navRef} className="nav-list" aria-label={t("Main navigation")}>
        {inBar.map(item => <NavItemLink key={item.key} item={item} />)}
        {overflow.length ? (
          <details ref={moreRef} className={`nav-more${overflowCurrent ? " has-current" : ""}`} onKeyDown={event => {
            const menu = event.currentTarget;
            if (event.key === "Escape" && menu.open) {
              event.preventDefault(); event.stopPropagation();
              menu.open = false; menu.querySelector("summary")?.focus();
            } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              const links = Array.from(menu.querySelectorAll<HTMLElement>(".nav-more-menu a"));
              if (!links.length) return;
              event.preventDefault();
              menu.open = true;
              const index = links.indexOf(document.activeElement as HTMLElement);
              const next = index < 0 ? (event.key === "ArrowDown" ? 0 : links.length - 1) : (index + (event.key === "ArrowDown" ? 1 : -1) + links.length) % links.length;
              links[next]?.focus();
            }
          }}>
            <summary className="nav-link" aria-label={overflowCurrent ? t("More, {page} selected", { page: overflow.find(item => item.current)?.label }) : t("More")}>{t("More")}<Chevron direction="down" /></summary>
            <div className="nav-more-menu">
              {overflow.map(item => <NavItemLink key={item.key} item={item} />)}
            </div>
          </details>
        ) : null}
      </nav>
      {measuring ? (
        <div ref={measureRef} className="nav-list nav-measure" aria-hidden="true" inert>
          {items.map(item => <NavItemLink key={item.key} item={item} measuring />)}
          <span className="nav-link nav-more-measure">{t("More")}<Chevron direction="down" /></span>
        </div>
      ) : null}
    </>
  );
}

/** Back and forward for the desktop apps, which have no browser toolbar. */
export function HistoryButtons() {
  const navigate = useNavigate();
  useLocation();
  const { furthest } = useHistoryTrail();
  const index = typeof window.history.state?.idx === "number" ? window.history.state.idx as number : 0;
  return (
    <div className="browse-history" role="group" aria-label={t("History")}>
      <button type="button" className="browse-history-button" aria-label={t("Back")} title={t("Back")} disabled={index <= 0} onClick={() => navigate(-1)}><Chevron direction="left" /></button>
      <button type="button" className="browse-history-button" aria-label={t("Forward")} title={t("Forward")} disabled={index >= furthest} onClick={() => navigate(1)}><Chevron direction="right" /></button>
    </div>
  );
}

type Suggestion = { key: string; to: string; name: string; note: string; image: string | null | undefined; person?: boolean };
const SUGGESTION_LIMIT = 6;
const PEOPLE_LIMIT = 2;
const SUGGESTION_DELAY_MS = 180;

/** Titles and people matching what has been typed so far. Null until the first answer for this text. */
function useSuggestions(runtime: VoltRuntimeLike | undefined, text: string) {
  const query = text.trim();
  const [found, setFound] = useState<{ query: string; items: Suggestion[]; total: number } | null>(null);
  useEffect(() => {
    if (!runtime || !query) { setFound(null); return; }
    let active = true;
    const timer = setTimeout(() => {
      void Promise.all([runtime.loadPlayerSearch(query, { limit: SUGGESTION_LIMIT, offset: 0 }), findPeople(runtime, query, PEOPLE_LIMIT)]).then(([data, people]) => {
        if (!active) return;
        const result = (data as { playerSearch: { totalCount: number; libraries: { library: PlayerLibrary; items: PlayerTitleCard[] }[] } }).playerSearch;
        const titles = result.libraries.flatMap(group => group.items.map((card): Suggestion => ({
          key: `${group.library.id}:${card.titleRef}`, to: playerTitleRoute(group.library.slug, card.titleSlug), name: card.title,
          note: [card.subtitle, group.library.name].filter(Boolean).join(" · "), image: card.posterUrl ?? card.backdropUrl,
        })));
        const cast = people.map((person): Suggestion => ({
          key: `person:${person.id}`, to: personRoute(person.id), name: person.name,
          note: `${t("Person")} · ${titleCountLabel(person.titleCount)}`, image: person.photoUrl, person: true,
        }));
        // Titles that start with the text come before titles that only contain it.
        const typed = foldText(query);
        const starts = (item: Suggestion) => foldText(item.name).startsWith(typed) ? 0 : 1;
        titles.sort((a, b) => starts(a) - starts(b));
        const shown = titles.slice(0, SUGGESTION_LIMIT - cast.length);
        // A name typed from its start is more likely meant than a title that mentions it.
        const items = cast.length && starts(cast[0]) < Math.min(...shown.map(starts), 1) ? [...cast, ...shown] : [...shown, ...cast];
        setFound({ query, items, total: result.totalCount + people.length });
      }).catch(() => { /* Enter still opens the Search page, which reports the problem. */ });
    }, SUGGESTION_DELAY_MS);
    return () => { active = false; clearTimeout(timer); };
  }, [runtime, query]);
  return query ? found : null;
}

const editing = (target: EventTarget | null) => target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));

/**
 * Bar search that grows when focused and suggests titles while typing. Enter
 * opens the highlighted title, or every result on the Search page.
 * "/" or Ctrl/Cmd+K focuses it, or the Search page's own field when it is open.
 */
export function QuickSearch({ runtime }: { runtime?: VoltRuntimeLike }) {
  const navigate = useNavigate();
  const location = useLocation();
  const inputRef = useRef<HTMLInputElement>(null);
  const formRef = useRef<HTMLFormElement>(null);
  const listId = useId();
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [highlighted, setHighlighted] = useState(-1);
  const suggestions = useSuggestions(runtime, open ? text : "");
  // The list's last row opens the Search page with everything that matched.
  const rows = suggestions ? suggestions.items.length + 1 : 0;
  // Reset while rendering: an effect could run after the first arrow key and undo it.
  const [highlightedIn, setHighlightedIn] = useState(suggestions);
  if (highlightedIn !== suggestions) { setHighlightedIn(suggestions); setHighlighted(-1); }
  const onDiscover = location.pathname === DISCOVER_ROUTE;

  useEffect(() => {
    if (isTelevision(navigator.userAgent)) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || location.pathname.startsWith("/player/watch/")) return;
      const slash = event.key === "/" && !event.ctrlKey && !event.metaKey && !event.altKey && !editing(event.target);
      const command = event.key.toLowerCase() === "k" && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey;
      if (!slash && !command) return;
      const pageField = onDiscover ? document.querySelector<HTMLInputElement>('#browse-content input[type="search"]') : null;
      const bar = inputRef.current;
      const target = pageField ?? (bar && bar.offsetParent !== null ? bar : null);
      event.preventDefault();
      if (target) { target.focus(); target.select(); }
      else navigate(DISCOVER_ROUTE);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [location.pathname, navigate, onDiscover]);

  const close = () => { setOpen(false); setText(""); inputRef.current?.blur(); };
  const searchRoute = (query: string) => query ? `${DISCOVER_ROUTE}?q=${encodeURIComponent(query)}` : DISCOVER_ROUTE;
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const chosen = suggestions?.items[highlighted];
    const query = text.trim();
    close();
    navigate(chosen ? chosen.to : searchRoute(query));
  };
  const onKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      event.preventDefault(); event.stopPropagation();
      close();
    } else if (rows && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      // One step past either end returns to the text field itself.
      setHighlighted(current => event.key === "ArrowDown" ? (current + 1 >= rows ? -1 : current + 1) : (current < 0 ? rows - 1 : current - 1));
    }
  };
  const optionId = (index: number) => `${listId}-${index}`;

  return (
    <form ref={formRef} className={`browse-mini-search${onDiscover ? " on-search-page" : ""}${text ? " has-text" : ""}`} role="search" onSubmit={submit}
      onFocus={() => setOpen(true)}
      onBlur={event => { if (!(event.relatedTarget instanceof Node && formRef.current?.contains(event.relatedTarget))) { setOpen(false); setText(""); } }}>
      <BrowseIcon name="search" />
      <input ref={inputRef} type="search" name="q" aria-label={t("Quick search")} title={t("Search (/)")}
        placeholder={t("Search titles and people")} enterKeyHint="search" autoComplete="off" value={text}
        role="combobox" aria-autocomplete="list" aria-expanded={rows > 0} aria-controls={rows ? listId : undefined}
        aria-activedescendant={rows && highlighted >= 0 ? optionId(highlighted) : undefined}
        onChange={event => { setText(event.currentTarget.value); setOpen(true); }} onKeyDown={onKeyDown} />
      <kbd className="browse-mini-search-hint" aria-hidden="true">/</kbd>
      {suggestions ? <div className="quick-results" id={listId} role="listbox" aria-label={t("Matching titles and people")}
        // Keep the field focused so the list stays open until the click lands.
        onPointerDown={event => event.preventDefault()} onMouseDown={event => event.preventDefault()}>
        {suggestions.items.map((item, index) => <Link key={item.key} id={optionId(index)} role="option"
          aria-selected={highlighted === index} tabIndex={-1} className={`quick-result${item.person ? " quick-result-person" : ""}`} to={item.to}
          onPointerMove={() => setHighlighted(index)} onClick={close}>
          <BrowseArtwork url={item.image} title={item.name} />
          <span><strong>{item.name}</strong><small>{item.note}</small></span>
        </Link>)}
        {!suggestions.items.length ? <p className="quick-results-empty">{t("Nothing matches “{query}”.", { query: suggestions.query })}</p> : null}
        <Link id={optionId(rows - 1)} role="option" aria-selected={highlighted === rows - 1} tabIndex={-1} className="quick-result quick-results-all"
          to={searchRoute(text.trim())} onPointerMove={() => setHighlighted(rows - 1)} onClick={close}>
          {suggestions.items.length ? plural(suggestions.total, "See all {count} result", "See all {count} results") : t("Open Search")}
        </Link>
      </div> : null}
    </form>
  );
}

/** True once the page has scrolled, so the bar can turn solid over the home artwork. */
export function useScrolled(threshold = 8) {
  const [scrolled, setScrolled] = useState(() => window.scrollY > threshold);
  useEffect(() => {
    const update = () => setScrolled(window.scrollY > threshold);
    update();
    window.addEventListener("scroll", update, { passive: true });
    return () => window.removeEventListener("scroll", update);
  }, [threshold]);
  return scrolled;
}
