import { useEffect } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { isTelevision, isTelevisionBackKey } from "./device";
import "./navigation.css";

const controls = 'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),summary,[tabindex="0"]';
const editing = (target: HTMLElement) => target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName);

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

export function BrowseNavigationSupport() {
  const location = useLocation();
  const navigate = useNavigate();
  useEffect(() => {
    const television = isTelevision(navigator.userAgent);
    // Watch has its own transport shortcuts and back action.
    if (location.pathname.startsWith("/player/watch/")) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      const current = document.activeElement instanceof HTMLElement ? document.activeElement : document.body;
      if (editing(current)) return;
      if (television && isTelevisionBackKey(event)) {
        if (document.querySelector(".browse-profile[open]")) return;
        if (location.pathname.replace(/\/$/, "") !== "/player") {
          event.preventDefault();
          if ((window.history.state?.idx ?? 0) > 0) navigate(-1);
          else navigate("/player");
        }
        return;
      }
      const nav = current.closest(".nav-more-menu") ? null : current.closest(".nav-list");
      if (!television && nav && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        // Links in the More menu are reached through its own button.
        const links = Array.from(nav.querySelectorAll<HTMLElement>(":scope > a, :scope > .nav-more > summary"));
        const index = links.indexOf(current);
        const next = event.key === "Home" ? 0 : event.key === "End" ? links.length - 1 : Math.max(0, Math.min(links.length - 1, index + (event.key === "ArrowLeft" ? -1 : 1)));
        event.preventDefault(); links[next]?.focus(); links[next]?.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      if (!television || !["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(event.key)) return;
      // Closed menus and offscreen vertical rows do not steal focus. Horizontal
      // shelf items can still be selected and scrolled into view with a remote.
      const scope = current.closest("[role=dialog],.browse-profile[open]") ?? document;
      const candidates = Array.from(scope.querySelectorAll<HTMLElement>(controls)).filter(item => {
        const rect = item.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && item.tabIndex >= 0 && !item.closest('[inert],[aria-hidden="true"]')
          && (!item.closest("details:not([open])") || item.tagName === "SUMMARY")
          && getComputedStyle(item).visibility !== "hidden";
      });
      const next = current === document.body ? candidates.find(item => item.getAttribute("aria-current") === "page") ?? candidates[0] : directionalTarget(current, candidates, event.key);
      if (next) { event.preventDefault(); next.focus({preventScroll:true}); next.scrollIntoView?.({block:"nearest",inline:"nearest"}); }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [location.pathname, navigate]);
  return null;
}
