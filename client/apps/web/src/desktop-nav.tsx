import { useEffect, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Link, useLocation, useNavigate, useNavigationType } from "react-router-dom";
import { BrowseIcon } from "./browse";
import { isTelevision } from "./device";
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
      <nav ref={navRef} className="nav-list" aria-label="Main navigation">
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
            <summary className="nav-link" aria-label={overflowCurrent ? `More, ${overflow.find(item => item.current)?.label} selected` : "More"}>More<Chevron direction="down" /></summary>
            <div className="nav-more-menu">
              {overflow.map(item => <NavItemLink key={item.key} item={item} />)}
            </div>
          </details>
        ) : null}
      </nav>
      {measuring ? (
        <div ref={measureRef} className="nav-list nav-measure" aria-hidden="true" inert>
          {items.map(item => <NavItemLink key={item.key} item={item} measuring />)}
          <span className="nav-link nav-more-measure">More<Chevron direction="down" /></span>
        </div>
      ) : null}
    </>
  );
}

/** Back and forward for the desktop apps, which have no browser toolbar. */
export function HistoryButtons() {
  const navigate = useNavigate();
  const location = useLocation();
  const navigationType = useNavigationType();
  const index = typeof window.history.state?.idx === "number" ? window.history.state.idx as number : 0;
  const [furthest, setFurthest] = useState(index);
  useEffect(() => {
    // A new page drops the forward entries; going back keeps them.
    setFurthest(current => navigationType === "PUSH" ? index : Math.max(current, index));
  }, [location.key, navigationType, index]);
  return (
    <div className="browse-history" role="group" aria-label="History">
      <button type="button" className="browse-history-button" aria-label="Back" title="Back" disabled={index <= 0} onClick={() => navigate(-1)}><Chevron direction="left" /></button>
      <button type="button" className="browse-history-button" aria-label="Forward" title="Forward" disabled={index >= furthest} onClick={() => navigate(1)}><Chevron direction="right" /></button>
    </div>
  );
}

const editing = (target: EventTarget | null) => target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));

/**
 * Bar search that grows when focused. Enter opens results on the Search page.
 * "/" or Ctrl/Cmd+K focuses it, or the Search page's own field when it is open.
 */
export function QuickSearch() {
  const navigate = useNavigate();
  const location = useLocation();
  const inputRef = useRef<HTMLInputElement>(null);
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

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const query = new FormData(event.currentTarget).get("q")?.toString().trim() ?? "";
    inputRef.current?.blur();
    if (inputRef.current) inputRef.current.value = "";
    navigate(query ? `${DISCOVER_ROUTE}?q=${encodeURIComponent(query)}` : DISCOVER_ROUTE);
  };
  const onKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key !== "Escape") return;
    event.preventDefault(); event.stopPropagation();
    event.currentTarget.value = "";
    event.currentTarget.blur();
  };

  return (
    <form className={`browse-mini-search${onDiscover ? " on-search-page" : ""}`} role="search" onSubmit={submit}>
      <BrowseIcon name="search" />
      <input ref={inputRef} type="search" name="q" aria-label="Quick search" title="Search (/)"
        placeholder="Search titles" enterKeyHint="search" autoComplete="off" onKeyDown={onKeyDown} />
      <kbd className="browse-mini-search-hint" aria-hidden="true">/</kbd>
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
