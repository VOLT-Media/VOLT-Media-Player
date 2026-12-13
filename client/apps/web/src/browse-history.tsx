import { createContext, useContext, useLayoutEffect, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";
import { useLocation, useNavigationType } from "react-router-dom";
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
type Entry = { values: Map<string, unknown>; bookmark?: Bookmark };
const EntryContext = createContext<Entry | undefined>(undefined);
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
  let entry = entries.current.get(location.key);
  if (tv && !entry) {
    entry = { values: new Map() };
    entries.current.set(location.key, entry);
    if (entries.current.size > 100) entries.current.delete(entries.current.keys().next().value!);
  }
  useLayoutEffect(() => {
    const root = document.getElementById("browse-content");
    if (!entry || !root) return;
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
  }, [entry, navigation]);
  return <EntryContext.Provider value={entry}>{children}</EntryContext.Provider>;
}
