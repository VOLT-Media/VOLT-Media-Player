import { useEffect, useRef } from "react";
import { useLocation, useNavigate, useNavigationType } from "react-router-dom";
import { playerWatchRoute } from "@volt/web-foundation";
import { isTelevision, isTelevisionBackKey, markTelevisionBackHandled } from "./device";
import { TELEVISION_PLAY_EVENT } from "./tv-cards";
import "./navigation.css";
import "./tv-browse.css";

export { televisionPlayAttributes, televisionPlayTarget, TELEVISION_PLAY_EVENT } from "./tv-cards";

const controls = 'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),summary,[tabindex="0"]';
const TEXT_INPUTS = /^(|text|search|password|email|url|tel|number)$/i;
const editing = (target: HTMLElement) => target.isContentEditable || /^(TEXTAREA|SELECT)$/.test(target.tagName)
  || target instanceof HTMLInputElement && (TEXT_INPUTS.test(target.type) || target.type === "range");

/**
 * Whether a remote's arrow should leave a form field. Up and Down always leave a
 * single-line field; Left and Right leave only at the start or end of the text.
 */
export function arrowLeavesField(target: HTMLElement, key: string): boolean {
  // A closed select opens with OK; arrows move on, as with any other control.
  if (target instanceof HTMLSelectElement) return true;
  if (!(target instanceof HTMLInputElement)) return false;
  if (target.readOnly) return true;
  if (target.type === "range") return key === "ArrowUp" || key === "ArrowDown";
  if (key === "ArrowUp" || key === "ArrowDown") return true;
  let start: number | null = null, end: number | null = null;
  try { start = target.selectionStart; end = target.selectionEnd; } catch { return true; }
  if (start === null || end === null) return true;
  return key === "ArrowLeft" ? start === 0 && end === 0 : start === target.value.length && end === target.value.length;
}
const OK_KEYS = ["Enter", "Select", "Accept"];
const DETAILS_KEYS = ["Info", "ContextMenu"];
/** Holding OK on a card opens its details instead of playing it. */
export const TELEVISION_LONG_PRESS_MS = 550;

/** Resolve directional focus from rendered geometry, including horizontal shelves. */
export function directionalTarget(current: HTMLElement, candidates: HTMLElement[], direction: string): HTMLElement | undefined {
  const from = current.getBoundingClientRect();
  const horizontal = direction === "ArrowLeft" || direction === "ArrowRight";
  const sign = direction === "ArrowLeft" || direction === "ArrowUp" ? -1 : 1;
  const cx = from.left + from.width / 2, cy = from.top + from.height / 2;
  return candidates.filter(item => item !== current).map(item => {
    const rect = item.getBoundingClientRect();
    const x = rect.left + rect.width / 2 - cx, y = rect.top + rect.height / 2 - cy;
    const forward = (horizontal ? x : y) * sign;
    const cross = Math.abs(horizontal ? y : x);
    const overlap = horizontal ? rect.top < from.bottom && rect.bottom > from.top : rect.left < from.right && rect.right > from.left;
    return { item, forward, score: forward + cross * 3 + (overlap ? 0 : 1000) };
  }).filter(item => item.forward > 1).sort((a,b) => a.score - b.score)[0]?.item;
}

/**
 * A description of a focused control that survives a re-render or a return
 * from another page, so Back can put focus on the exact card it left.
 */
export function focusFingerprint(element: HTMLElement): string {
  const key = [element.tagName, element.getAttribute("href") ?? "", element.getAttribute("aria-label") ?? "",
    (element.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 80)].join("\u0001");
  const index = Array.from(document.querySelectorAll<HTMLElement>(element.tagName)).filter(item => sameControl(item, key)).indexOf(element);
  return `${key}\u0002${Math.max(0, index)}`;
}

function sameControl(element: HTMLElement, key: string): boolean {
  return [element.tagName, element.getAttribute("href") ?? "", element.getAttribute("aria-label") ?? "",
    (element.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 80)].join("\u0001") === key;
}

export function findFingerprint(fingerprint: string): HTMLElement | null {
  const [key, rawIndex] = fingerprint.split("\u0002");
  const tag = key.split("\u0001")[0];
  if (!/^[A-Z0-9-]+$/i.test(tag)) return null;
  const matches = Array.from(document.querySelectorAll<HTMLElement>(tag)).filter(item => sameControl(item, key));
  return matches[Number(rawIndex)] ?? matches[0] ?? null;
}

const FOCUS_MEMORY_KEY = "volt.player.tv.focus";
function readFocusMemory(): Record<string, string> {
  try { return JSON.parse(window.sessionStorage.getItem(FOCUS_MEMORY_KEY) ?? "{}") as Record<string, string>; } catch { return {}; }
}
function rememberFocus(locationKey: string, fingerprint: string) {
  try {
    const memory = readFocusMemory();
    memory[locationKey] = fingerprint;
    const keys = Object.keys(memory);
    for (const stale of keys.slice(0, Math.max(0, keys.length - 40))) delete memory[stale];
    window.sessionStorage.setItem(FOCUS_MEMORY_KEY, JSON.stringify(memory));
  } catch { /* Focus memory is a convenience; private browsing may refuse storage. */ }
}

function visibleControls(scope: ParentNode): HTMLElement[] {
  return Array.from(scope.querySelectorAll<HTMLElement>(controls)).filter(item => {
    const rect = item.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0 && item.tabIndex >= 0 && !item.closest('[inert],[aria-hidden="true"]')
      && (!item.closest("details:not([open])") || item.tagName === "SUMMARY")
      && getComputedStyle(item).visibility !== "hidden";
  });
}

function focusAndReveal(element: HTMLElement, block: ScrollLogicalPosition = "nearest") {
  element.focus({ preventScroll: true });
  element.scrollIntoView?.({ block, inline: "nearest" });
}

/** Wait for a page's content to render, then place focus, giving up after a few seconds. */
function whenReady(find: () => HTMLElement | null | undefined, apply: (element: HTMLElement) => void, fallback?: () => void, timeoutMs = 4000) {
  let done = false;
  const attempt = () => {
    if (done) return;
    const active = document.activeElement;
    // The viewer already moved; never yank focus back.
    if (active && active !== document.body && active.id !== "browse-content" && active.isConnected
      && !active.closest(".sidebar,.browse-side-rail")) { finish(); return; }
    const element = find();
    if (element) { finish(); apply(element); }
  };
  const observer = typeof MutationObserver === "undefined" ? null : new MutationObserver(attempt);
  const timer = window.setTimeout(() => { if (!done) { finish(); fallback?.(); } }, timeoutMs);
  const retry = window.setTimeout(attempt, 800);
  function finish() { done = true; observer?.disconnect(); window.clearTimeout(timer); window.clearTimeout(retry); }
  observer?.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["disabled", "hidden"] });
  attempt();
  return finish;
}

function launchState(resume: boolean) {
  return { autostart: true, startMode: resume ? "resume" : "beginning",
    launchToken: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}` };
}

export function BrowseNavigationSupport() {
  const location = useLocation();
  const navigate = useNavigate();
  const navigationType = useNavigationType();
  const lastContentFocus = useRef<HTMLElement | null>(null);
  const longPress = useRef<{ element: HTMLElement; timer: number; fired: boolean } | null>(null);

  // Remember the focused control for this history entry, and restore it on Back.
  useEffect(() => {
    if (!isTelevision(navigator.userAgent) || location.pathname.startsWith("/player/watch/")) return;
    const onFocus = (event: FocusEvent) => {
      const target = event.target;
      if (!(target instanceof HTMLElement) || target === document.body) return;
      if (target.closest("#browse-content")) lastContentFocus.current = target;
      if (target.closest("#browse-content,.sidebar,.browse-side-rail")) rememberFocus(location.key, focusFingerprint(target));
    };
    document.addEventListener("focusin", onFocus);
    const saved = navigationType === "POP" ? readFocusMemory()[location.key] : undefined;
    const started = Date.now();
    const primary = () => document.querySelector<HTMLElement>(
      "#browse-content [data-tv-primary]:not([disabled]), #browse-content .primary-button:not([disabled])");
    const cancel = saved
      ? whenReady(() => findFingerprint(saved), element => focusAndReveal(element, "center"),
        () => { const element = primary() ?? visibleControls(document.getElementById("browse-content") ?? document)[0]; if (element) focusAndReveal(element); })
      : whenReady(() => primary() ?? (Date.now() - started > 700 ? visibleControls(document.getElementById("browse-content") ?? document)[0] : null),
        element => focusAndReveal(element), () => {
        const element = visibleControls(document.getElementById("browse-content") ?? document)[0];
        const active = document.activeElement;
        if (element && (!active || active === document.body || active.id === "browse-content" || active.closest(".sidebar,.browse-side-rail"))) focusAndReveal(element);
      }, 2500);
    return () => { cancel(); document.removeEventListener("focusin", onFocus); };
  }, [location.key, location.pathname, navigationType]);

  useEffect(() => {
    const television = isTelevision(navigator.userAgent);
    // Watch has its own transport shortcuts and back action.
    if (location.pathname.startsWith("/player/watch/")) return;
    const play = (element: HTMLElement) => {
      const ref = element.dataset.tvPlay;
      if (!ref) return;
      if (ref === "deferred") { element.dispatchEvent(new CustomEvent(TELEVISION_PLAY_EVENT, { bubbles: true })); return; }
      navigate(playerWatchRoute(ref), { state: launchState(element.dataset.tvResume !== "false") });
    };
    const onKeyUp = (event: KeyboardEvent) => {
      const press = longPress.current;
      if (!press || !OK_KEYS.includes(event.key)) return;
      longPress.current = null;
      window.clearTimeout(press.timer);
      event.preventDefault();
      if (!press.fired) play(press.element);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      const current = document.activeElement instanceof HTMLElement ? document.activeElement : document.body;
      // OK toggles switches and checkboxes, which browsers only toggle with Space.
      if (television && OK_KEYS.includes(event.key) && current instanceof HTMLInputElement && /^(checkbox|radio)$/.test(current.type)) {
        event.preventDefault(); current.click(); return;
      }
      if (editing(current) && !(television && ["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(event.key) && arrowLeavesField(current, event.key))) return;
      if (television && current.dataset.tvPlay) {
        if (DETAILS_KEYS.includes(event.key)) { event.preventDefault(); current.click(); return; }
        if (OK_KEYS.includes(event.key)) {
          event.preventDefault();
          if (event.repeat || longPress.current) return;
          const press = { element: current, fired: false, timer: 0 };
          press.timer = window.setTimeout(() => { press.fired = true; current.click(); }, TELEVISION_LONG_PRESS_MS);
          longPress.current = press;
          return;
        }
      }
      const inMenu = !!current.closest(".sidebar .nav-list, .browse-side-rail");
      if (television && isTelevisionBackKey(event)) {
        if (document.querySelector(".browse-profile[open]")) return;
        const home = location.pathname.replace(/\/$/, "") === "/player";
        if (inMenu && home) return; // The host offers to exit from the Home menu.
        if (inMenu) {
          // Back closes the menu and returns to where the viewer was.
          event.preventDefault(); markTelevisionBackHandled();
          const back = lastContentFocus.current?.isConnected ? lastContentFocus.current : visibleControls(document.getElementById("browse-content") ?? document)[0];
          if (back) focusAndReveal(back); else current.blur();
          return;
        }
        if (home) {
          // On Home, Back opens the menu with focus where you are now.
          const here = document.querySelector<HTMLElement>('.sidebar .nav-list [aria-current="page"], .browse-side-rail [aria-current="page"]');
          if (here && visibleControls(document).includes(here)) { event.preventDefault(); markTelevisionBackHandled(); focusAndReveal(here); }
          return;
        }
        event.preventDefault(); markTelevisionBackHandled();
        if ((window.history.state?.idx ?? 0) > 0) navigate(-1);
        else navigate("/player");
        return;
      }
      const nav = current.closest(".nav-list");
      if (!television && nav && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        const links = Array.from(nav.querySelectorAll<HTMLAnchorElement>("a"));
        const index = links.indexOf(current as HTMLAnchorElement);
        const next = event.key === "Home" ? 0 : event.key === "End" ? links.length - 1 : Math.max(0, Math.min(links.length - 1, index + (event.key === "ArrowLeft" ? -1 : 1)));
        event.preventDefault(); links[next]?.focus(); links[next]?.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      if (!television || !["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(event.key)) return;
      // Right from the menu closes it and goes back to the card the viewer left.
      if (inMenu && event.key === "ArrowRight" && current.closest(".sidebar") && lastContentFocus.current?.isConnected
        && visibleControls(document).includes(lastContentFocus.current)) {
        event.preventDefault(); focusAndReveal(lastContentFocus.current); return;
      }
      // Closed menus and offscreen vertical rows do not steal focus. Horizontal
      // shelf items can still be selected and scrolled into view with a remote.
      const scope = current.closest("[role=dialog],.browse-profile[open]") ?? document;
      const candidates = visibleControls(scope);
      const next = current === document.body || current.id === "browse-content"
        ? candidates.find(item => item.closest("#browse-content") && (item.matches(".primary-button,[data-tv-primary]")))
          ?? candidates.find(item => item.getAttribute("aria-current") === "page") ?? candidates[0]
        : directionalTarget(current, candidates, event.key);
      if (next) { event.preventDefault(); next.focus({preventScroll:true}); next.scrollIntoView?.({block:"nearest",inline:"nearest"}); }
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("keyup", onKeyUp);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("keyup", onKeyUp);
      if (longPress.current) { window.clearTimeout(longPress.current.timer); longPress.current = null; }
    };
  }, [location.pathname, navigate]);
  return null;
}
