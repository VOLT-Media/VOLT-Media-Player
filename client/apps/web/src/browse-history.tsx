import { createContext, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";
import { Link, useLocation, useNavigate, useNavigationType, type LinkProps } from "react-router-dom";
import { isTelevision } from "./device";

type Bookmark = {
  identity: string;
  region: string;
  index: number;
  position: number;
  windowX: number;
  windowY: number;
  scroll: { left: number; top: number }[];
};
type Entry = {
  values: Map<string, unknown>;
  /** The focused control and every scroll offset around it (remote navigation). */
  bookmark?: Bookmark;
  /** Page and shelf offsets, kept up to date as a pointer or keyboard scrolls. */
  page?: { x: number; y: number };
  rails?: Map<string, number>;
};
const EntryContext = createContext<Entry | undefined>(undefined);

type Trail = {
  /** The newest entry Forward can still reach. */
  furthest: number;
  /** The address one step back, or null when this is the first page. */
  previous: string | null;
};
const TrailContext = createContext<Trail>({ furthest: 0, previous: null });
export const useHistoryTrail = () => useContext(TrailContext);

const TRAIL_KEY = "volt.player.history";
/** How long Back keeps trying to reach the old position while the page loads. */
const RESTORE_LIMIT_MS = 4_000;

function historyIndex() {
  const index = window.history.state?.idx;
  return typeof index === "number" ? index : 0;
}

/** Browser history outlives a reload, so the trail beside it has to as well. */
function readTrail(): (string | null)[] {
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(TRAIL_KEY) ?? "[]");
    return Array.isArray(value) ? value.map(item => typeof item === "string" ? item : null) : [];
  } catch { return []; }
}
const controls = "a[href],button,input,select,[tabindex]";
const regionSelector = "[data-browse-rail],[data-browse-region],section[aria-label],[role=group][aria-label]";

function identity(element: HTMLElement) {
  return element.dataset.browseItem ?? element.getAttribute("href") ?? element.getAttribute("aria-label") ?? element.textContent;
}
function regionName(element: HTMLElement) {
  const region = element.closest<HTMLElement>(regionSelector);
  return region?.dataset.browseRail ?? region?.dataset.browseRegion ?? region?.getAttribute("aria-label") ?? "";
}
function matches(root: HTMLElement, id: string, region: string) {
  return Array.from(root.querySelectorAll<HTMLElement>(controls)).filter(el => identity(el) === id && regionName(el) === region);
}

function eligible(element: HTMLElement) {
  return element.tabIndex >= 0 && !element.matches(":disabled") && !element.closest('[hidden],[inert],[aria-hidden="true"]');
}

function regionItems(root: HTMLElement, region: string) {
  const items = Array.from(root.querySelectorAll<HTMLElement>(controls)).filter(el => regionName(el) === region && eligible(el));
  const media = items.filter(el => el.hasAttribute("data-browse-item") && !el.hasAttribute("data-browse-details"));
  return media.length ? media : items.filter(el => !el.hasAttribute("data-browse-details"));
}

function nearest(root: HTMLElement, bookmark: Bookmark) {
  const match = Array.from(root.querySelectorAll<HTMLElement>(controls)).find(el => identity(el) === bookmark.identity && eligible(el));
  if (match) return match;
  const items = regionItems(root, bookmark.region);
  return items[Math.max(0, Math.min(bookmark.position, items.length - 1))];
}

export function useBrowseState<T>(key: string, initial: T): [T, Dispatch<SetStateAction<T>>] {
  const entry = useContext(EntryContext);
  const read = () => entry?.values.has(key) ? entry.values.get(key) as T : initial;
  const [state, setState] = useState(() => ({ entry, key, value: read() }));
  if (state.entry !== entry || state.key !== key) {
    setState({ entry, key, value: read() });
  }
  return [state.value, update => setState(previous => {
    const value = typeof update === "function" ? (update as (previous: T) => T)(previous.value) : update;
    entry?.values.set(key, value);
    return { entry, key, value };
  })];
}

export function BrowseHistory({children}: { children: ReactNode }) {
  const location = useLocation();
  const navigation = useNavigationType();
  const entries = useRef(new Map<string, Entry>());
  const tv = isTelevision(navigator.userAgent);
  const trail = useRef<{ key: string | null; paths: (string | null)[] }>({ key: null, paths: [] });
  const index = historyIndex();
  if (trail.current.key !== location.key) {
    const paths = trail.current.key === null ? readTrail() : trail.current.paths.slice();
    // A new page drops everything Forward could reach; Back and Forward keep it.
    if (navigation === "PUSH") paths.length = Math.min(paths.length, index);
    while (paths.length < index) paths.push(null);
    paths[index] = location.pathname + location.search;
    trail.current = { key: location.key, paths };
  }
  const furthest = trail.current.paths.length - 1;
  const previous = index > 0 ? trail.current.paths[index - 1] ?? null : null;
  const trailValue = useMemo(() => ({ furthest, previous }), [furthest, previous]);
  useEffect(() => {
    try { sessionStorage.setItem(TRAIL_KEY, JSON.stringify(trail.current.paths)); } catch { /* Private browsing. */ }
  }, [location.key]);
  useEffect(() => {
    if (!("scrollRestoration" in window.history)) return;
    const before = window.history.scrollRestoration;
    window.history.scrollRestoration = "manual";
    return () => { window.history.scrollRestoration = before; };
  }, []);
  let entry = entries.current.get(location.key);
  if (!entry) {
    entry = { values: new Map() };
    entries.current.set(location.key, entry);
    if (entries.current.size > 100) entries.current.delete(entries.current.keys().next().value!);
  }
  const shownPath = useRef<string | null>(null);
  useLayoutEffect(() => {
    const path = location.pathname + (new URLSearchParams(location.search).get("channel") ?? "") +
      JSON.stringify((location.state as { music?: unknown } | null)?.music ?? "");
    const first = shownPath.current === null;
    const changed = !first && shownPath.current !== path;
    shownPath.current = path;
    // The app can also start on a page other than Home, where nothing else takes focus.
    if (first && tv && document.activeElement === document.body) document.getElementById("browse-content")?.focus({ preventScroll: true });
    if (!changed || location.hash) return;
    if (navigation === "POP" && (entry?.bookmark || entry?.page?.y)) return;
    // A page that was just opened starts at its top, not at the last page's offset.
    window.scrollTo(0, 0);
    const root = document.getElementById("browse-content");
    if (!root) return;
    root.scrollTop = 0;
    // The card that opened this page is gone. Hold focus in the content so the
    // remote starts on the new page's first control instead of on nothing.
    if (tv && (document.activeElement === document.body || !document.activeElement)) root.focus({ preventScroll: true });
  }, [location.key]);
  useLayoutEffect(() => {
    const root = document.getElementById("browse-content");
    if (tv || !entry || !root) return;
    const saved = navigation === "POP" ? { page: entry.page, rails: new Map(entry.rails) } : null;
    let restoring = !!saved && (!!saved.page?.y || saved.rails.size > 0);
    let frame = 0;
    const deadline = performance.now() + RESTORE_LIMIT_MS;
    const stop = () => { restoring = false; cancelAnimationFrame(frame); };
    function restore() {
      if (!restoring || !saved) return;
      let done = true;
      for (const rail of root!.querySelectorAll<HTMLElement>("[data-browse-rail]")) {
        const left = saved.rails.get(rail.dataset.browseRail ?? "");
        if (left === undefined) continue;
        rail.scrollLeft = left;
        if (Math.abs(rail.scrollLeft - left) <= 1) saved.rails.delete(rail.dataset.browseRail ?? "");
      }
      if (saved.page && Math.abs(window.scrollY - saved.page.y) > 1) {
        window.scrollTo(saved.page.x, saved.page.y);
        done = Math.abs(window.scrollY - saved.page.y) <= 1;
      }
      // Shelves above can still load and push the page down, so one quiet
      // match is not the end: hold the position until the limit or any input.
      if (done && !saved.rails.size && performance.now() > deadline - RESTORE_LIMIT_MS + 600) { stop(); return; }
      if (performance.now() > deadline) { stop(); return; }
      frame = requestAnimationFrame(restore);
    }
    function remember(event: Event) {
      if (restoring || !entry) return;
      if (event.target instanceof HTMLElement && event.target.dataset.browseRail !== undefined) {
        (entry.rails ??= new Map()).set(event.target.dataset.browseRail, event.target.scrollLeft);
      } else if (event.target === document) entry.page = { x: window.scrollX, y: window.scrollY };
    }
    if (restoring) restore();
    document.addEventListener("scroll", remember, { capture: true, passive: true });
    const inputs = ["wheel", "touchstart", "pointerdown", "keydown"] as const;
    for (const name of inputs) window.addEventListener(name, stop, { capture: true, passive: true });
    return () => {
      stop();
      document.removeEventListener("scroll", remember, true);
      for (const name of inputs) window.removeEventListener(name, stop, true);
    };
  }, [entry, navigation, tv]);
  useLayoutEffect(() => {
    const root = document.getElementById("browse-content");
    if (!tv || !entry || !root) return;
    const saved = entry.bookmark;
    let observer: MutationObserver | undefined;
    let resize: ResizeObserver | undefined;
    let fallbackTimer: ReturnType<typeof setTimeout> | undefined;
    let allowFallback = false;
    let lastFocused: HTMLElement | undefined;
    function stop() {
      observer?.disconnect();
      resize?.disconnect();
      clearTimeout(fallbackTimer);
      root!.removeAttribute("data-restoring-focus");
    }
    function restore() {
      if (!saved || !root) return;
      const exact = matches(root, saved.identity, saved.region)[saved.index];
      if ((!exact || !eligible(exact)) && allowFallback) {
        const target = nearest(root, saved);
        if (target) {
          stop();
          target.focus({ preventScroll: true });
          target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
        }
        return;
      }
      if (!exact || !eligible(exact)) return;
      const target = exact;
      if (document.activeElement !== target) target.focus({preventScroll: true});
      lastFocused = target;
      let positioned = true;
      let parent = target.parentElement;
      for (let depth = 0; parent; depth++, parent = parent.parentElement) {
        const pos = saved.scroll[depth];
        if (pos) {
          parent.scrollLeft = pos.left;
          parent.scrollTop = pos.top;
          if (Math.abs(parent.scrollLeft - pos.left) > 1 || Math.abs(parent.scrollTop - pos.top) > 1) positioned = false;
        }
      }
      if (window.scrollX !== saved.windowX || window.scrollY !== saved.windowY) window.scrollTo(saved.windowX, saved.windowY);
      if (positioned && Math.abs(window.scrollY - saved.windowY) <= 1 && Math.abs(window.scrollX - saved.windowX) <= 1) stop();
    }
    if (navigation === "POP" && saved) {
      root.dataset.restoringFocus = "";
      if (window.scrollX !== saved.windowX || window.scrollY !== saved.windowY) window.scrollTo(saved.windowX, saved.windowY);
      observer = new MutationObserver(restore);
      observer.observe(root, {childList: true, subtree: true, attributes: true, attributeFilter: ["disabled","href","aria-label"]});
      if (typeof ResizeObserver !== "undefined") {
        resize = new ResizeObserver(restore);
        resize.observe(root.querySelector(".page-wrap") ?? root);
      }
      restore();
      if (root.hasAttribute("data-restoring-focus")) {
        fallbackTimer = setTimeout(() => { allowFallback = true; restore(); }, 1200);
      }
    }
    function capture(event: Event) {
      if (event.type === "click") stop();
      if (root?.hasAttribute("data-restoring-focus")) return;
      let target = event.target instanceof Element ? event.target.closest<HTMLElement>(controls) : null;
      if (!target || !root || !root.contains(target) || !entry || !eligible(target)) return;
      // Holding OK opens the secondary action while focus stays on the playable card.
      if (event instanceof MouseEvent && event.detail === 0 && target.matches("[data-browse-details]")) {
        const primary = target.closest("[data-browse-card]")?.querySelector<HTMLElement>("[data-browse-primary]");
        if (primary && primary === document.activeElement) target = primary;
      }
      lastFocused = target;
      const id = identity(target);
      if (!id) return;
      const region = regionName(target);
      const scroll: Bookmark["scroll"] = [];
      let parent = target.parentElement;
      for (; parent; parent = parent.parentElement) {
        scroll.push({ left: parent.scrollLeft, top: parent.scrollTop});
      }
      entry.bookmark = { identity: id, region, index: matches(root, id, region).indexOf(target),
        position: regionItems(root, region).indexOf(target.closest("[data-browse-card]")?.querySelector<HTMLElement>("[data-browse-primary]") ?? target),
        windowX: window.scrollX, windowY: window.scrollY, scroll };
    }
    const changes = new MutationObserver(() => {
      if (!entry.bookmark || !lastFocused || root.contains(lastFocused) || document.activeElement !== document.body) return;
      const bookmark = entry.bookmark;
      const target = matches(root, bookmark.identity, bookmark.region)[bookmark.index] ?? nearest(root, bookmark) ??
        Array.from(root.querySelectorAll<HTMLElement>(".primary-button,[data-browse-primary]")).find(eligible);
      if (target && eligible(target)) {
        target.focus({ preventScroll: true });
        target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
      }
    });
    changes.observe(root, { childList: true, subtree: true });
    root.addEventListener("click", capture, true);
    root.addEventListener("focusin", capture);
    document.addEventListener("keydown", stop, true);
    document.addEventListener("pointerdown", stop, true);
    return () => {
      stop();
      changes.disconnect();
      root.removeEventListener("click", capture, true);
      root.removeEventListener("focusin", capture);
      document.removeEventListener("keydown", stop, true);
      document.removeEventListener("pointerdown", stop, true);
    };
  }, [entry, navigation, tv]);
  return <TrailContext.Provider value={trailValue}><EntryContext.Provider value={entry}>{children}</EntryContext.Provider></TrailContext.Provider>;
}

/**
 * A link up to a parent page. When that page is the one just left, it goes back
 * to it instead of opening a second copy, so its scroll, filters and focus return.
 */
export function BackLink({ to, onClick, ...props }: Omit<LinkProps, "to"> & { to: string }) {
  const { previous } = useHistoryTrail();
  const navigate = useNavigate();
  const parent = previous?.split("?")[0].replace(/\/$/, "") === to.split("?")[0].replace(/\/$/, "");
  return <Link {...props} to={to} onClick={event => {
    onClick?.(event);
    if (event.defaultPrevented || !parent || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    navigate(-1);
  }} />;
}
