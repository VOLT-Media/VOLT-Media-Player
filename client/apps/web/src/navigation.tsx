import { useEffect } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { isTelevision, isTelevisionBackKey } from "./device";
import { installRemoteInput, useGamepadNavigation, usingGamepad } from "./remote-input";
import { installCardRemote } from "./card-remote";
import "./navigation.css";

const controls = 'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),summary,[tabindex="0"]';
const skipLink = ".browse-skip-link";
/** A loading page with no new content for this long gets focus on whatever it has. */
const CONTENT_SETTLE_MS = 700;
const editing = (target: HTMLElement) => target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName);

/** Left at the start of a text field, or Right at its end, moves on instead of doing nothing. */
function leavesField(field: HTMLElement, key: string) {
  if (!(field instanceof HTMLInputElement) || !/^(text|search|url|tel|password)$/.test(field.type)) return false;
  if (field.selectionStart !== field.selectionEnd) return false;
  return key === "ArrowLeft" ? field.selectionStart === 0 : key === "ArrowRight" && field.selectionEnd === field.value.length;
}

/** Pages laid out in columns whose rows rarely line up, each listed from left to right. */
const columnLayouts = [[".settings-sections", ".settings-content"], [".studio-nav", ".music-catalog", ".studio-queue"]];

/** The groups of controls on a title page, from top to bottom. */
const titleGroups = [".preview-actions", ".version-list", ".preview-tabs"];

/** Up and Down stay in a column; Left and Right cross to the next one even when nothing there is level. */
function columnTarget(current: HTMLElement, items: HTMLElement[], key: string) {
  for (const layout of columnLayouts) {
    const index = layout.findIndex(column => current.closest(column));
    if (index < 0) continue;
    const inColumn = (column: string) => items.filter(item => item.closest(column));
    const own = directionalTarget(current, inColumn(layout[index]), key);
    if (own) return own;
    if (key === "ArrowDown" || key === "ArrowUp") {
      // Past the end of a column comes whatever is outside them all, such as the music bar.
      return directionalTarget(current, items.filter(item => !item.closest(layout.join())), key) ?? (key === "ArrowDown" ? current : undefined);
    }
    for (let next = index + (key === "ArrowRight" ? 1 : -1); layout[next]; next += key === "ArrowRight" ? 1 : -1) {
      const column = inColumn(layout[next]);
      const target = column.find(item => item.matches('[aria-pressed="true"],[aria-current="page"]') && next < index) ??
        directionalTarget(current, column, key) ?? column.find(item => item.matches("[data-tv-primary]")) ?? column[0];
      if (target) return target;
    }
  }
}

/** Resolve directional focus from rendered geometry, including horizontal shelves. */
export function directionalTarget(current: HTMLElement, candidates: HTMLElement[], direction: string): HTMLElement | undefined {
  const from = current.getBoundingClientRect();
  const horizontal = direction === "ArrowLeft" || direction === "ArrowRight";
  const sign = direction === "ArrowLeft" || direction === "ArrowUp" ? -1 : 1;
  const cx = from.left + from.width / 2, cy = from.top + from.height / 2;
  const ahead = candidates.filter(item => item !== current).map(item => {
    const rect = item.getBoundingClientRect();
    const x = rect.left + rect.width / 2 - cx, y = rect.top + rect.height / 2 - cy;
    const forward = (horizontal ? x : y) * sign;
    const cross = Math.abs(horizontal ? y : x);
    const overlap = horizontal ? rect.top < from.bottom && rect.bottom > from.top : rect.left < from.right && rect.right > from.left;
    const edge = direction === "ArrowDown" ? rect.top - from.bottom : direction === "ArrowUp" ? from.top - rect.bottom :
      direction === "ArrowRight" ? rect.left - from.right : from.left - rect.right;
    return { item, forward, cross, edge, overlap };
  }).filter(item => item.forward > 1 && (horizontal ? item.overlap : item.edge >= -4));
  const nearestEdge = Math.min(...ahead.map(item => item.edge));
  // Buttons in one row can differ slightly in height or enlarge on focus.
  return ahead.filter(item => item.edge <= nearestEdge + 12)
    .sort((a,b) => Number(b.overlap) - Number(a.overlap) || a.cross - b.cross || a.forward - b.forward)[0]?.item;
}

/** Grid cards share a row start, even when captions and focus transforms change their bounds. */
function verticalGridTarget(current: HTMLElement, items: HTMLElement[], key: string) {
  const grid = current.closest(".expandable-grid");
  const card = current.closest("[data-browse-card]") ?? current;
  if (!grid || card.parentElement !== grid || (key !== "ArrowDown" && key !== "ArrowUp")) return;
  const from = current.getBoundingClientRect();
  const direction = key === "ArrowDown" ? 1 : -1;
  const rows = items.filter(item => (item.closest("[data-browse-card]") ?? item).parentElement === grid).map(item => {
    const rect = item.getBoundingClientRect();
    return {item, distance:(rect.top - from.top) * direction, across: Math.abs(rect.left + rect.width / 2 - from.left - from.width / 2)};
  }).filter(card => card.distance > from.height / 2);
  const nearestRow = Math.min(...rows.map(card => card.distance));
  return rows.filter(card => card.distance <= nearestRow + 12).sort((a,b) => a.across - b.across)[0]?.item;
}

/** An episode's own tick and rating come before those of a neighbour whose card is shorter. */
function episodeTarget(current: HTMLElement, items: HTMLElement[], key: string) {
  const card = current.closest(".episode-card");
  if (card && (key === "ArrowDown" || key === "ArrowUp")) return directionalTarget(current, items.filter(item => card.contains(item)), key);
}

function visible(item: HTMLElement) {
  const rect = item.getBoundingClientRect();
  return rect.width > 0 && rect.height > 0 && item.tabIndex >= 0 && !item.matches(skipLink) &&
    !item.closest('[inert],[aria-hidden="true"],[aria-disabled="true"],[hidden]') && (!item.closest("details:not([open])") || item.tagName === "SUMMARY") &&
    getComputedStyle(item).visibility !== "hidden";
}

// Enter the visible part of the next Home row. A short link in its heading can
// otherwise beat every card below it, even from the opposite side of the TV.
function homeRowTarget(current: HTMLElement, items: HTMLElement[], direction: string) {
  if (direction !== "ArrowUp" && direction !== "ArrowDown") return;
  const home = current.closest(".home-layout");
  if (!home || !current.closest(".home-feature,.home-continue,.recent-grid")) return;
  const targets = items.filter(item => {
    if (!home.contains(item)) return false;
    if (item.matches(".home-feature .primary-button")) return true;
    if (!item.matches(".home-continue [data-browse-primary],.recent-grid [data-browse-primary]")) return false;
    const rail = item.closest("[data-browse-rail]");
    if (!rail) return true;
    const box = item.getBoundingClientRect(), bounds = rail.getBoundingClientRect();
    const center = box.left + box.width / 2;
    return center >= bounds.left && center <= bounds.right;
  });
  return verticalGridTarget(current, targets, direction) ?? directionalTarget(current, targets, direction);
}

/** The element that scrolls the page. TV Home scrolls its own column so the key hints stay put. */
function pageScroller(target: HTMLElement) {
  const main = target.closest<HTMLElement>("#browse-content");
  if (main && /auto|scroll/.test(getComputedStyle(main).overflowY)) return main;
  return document.scrollingElement as HTMLElement | null ?? document.documentElement;
}

/** Scrolls a newly focused control into view; near the top of the page, shows the page from its very top. */
export function revealFocused(target: HTMLElement) {
  const scroller = pageScroller(target);
  const origin = scroller.id === "browse-content" ? scroller.getBoundingClientRect().top : 0;
  const top = target.getBoundingClientRect().top - origin + scroller.scrollTop;
  if (scroller.scrollTop > 0 && top < window.innerHeight * 0.6 && !target.closest(".sidebar")) {
    scroller.scrollTo?.({ top: 0 });
    if (scroller.scrollTop !== 0) scroller.scrollTop = 0;
  }
  target.scrollIntoView?.({block:"nearest", inline:"nearest"});
}

/**
 * Focuses the page's main control: the search keys, Play, or the first card.
 * With `settled` false the page may still be loading, so a link or filter that
 * arrives before them waits for them instead of taking focus.
 */
export function focusBrowseContent(settled = true) {
  const main = document.getElementById("browse-content");
  if (!main) return;
  const items = Array.from(main.querySelectorAll<HTMLElement>(controls)).filter(visible);
  // A text field comes last: on a TV, focusing one covers the page with the system keyboard.
  const preferred = items.find(item => item.matches("[data-tv-primary]")) ??
    items.find(item => item.matches('.primary-button,[data-browse-primary]'));
  if (!preferred && !settled) {
    if (document.activeElement !== main) main.focus({preventScroll:true});
    return;
  }
  const target = preferred ?? items.find(item => item.matches('input[type=search]')) ?? items[0] ?? main;
  target.focus({preventScroll:true});
  revealFocused(target);
}

const desktopCard = ".browse-title,.person-card,.continue-play,.episode-preview,.category-tile";

/** With a keyboard, arrows walk between the cards of the shelf or grid that already has focus. */
function moveBetweenCards(event: KeyboardEvent, current: HTMLElement) {
  if (event.shiftKey || !["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(event.key) || !current.matches(desktopCard)) return false;
  const group = current.closest<HTMLElement>("[data-browse-rail],.expandable-grid,.catalog-grid,.person-titles,.saved-grid");
  if (!group) return false;
  const cards = Array.from(group.querySelectorAll<HTMLElement>(desktopCard)).filter(visible);
  const next = verticalGridTarget(current, cards, event.key) ?? directionalTarget(current, cards, event.key);
  // Up and Down keep scrolling the page where there is no card that way.
  if (!next) return false;
  event.preventDefault();
  next.focus({preventScroll:true});
  next.scrollIntoView?.({block:"nearest",inline:"nearest"});
  return true;
}

function currentMenuLink(sidebar: Element) {
  return sidebar.querySelector<HTMLElement>('.nav-list [aria-current="page"]') ??
    sidebar.querySelector<HTMLElement>('.nav-list a[href="/player"]');
}

/** Puts the remote on a page's main control. Rendered beside the page, so that the page exists when this runs. */
export function BrowseContentFocus() {
  const location = useLocation();
  const gamepad = useGamepadNavigation();
  useEffect(() => {
    const tvDevice = isTelevision(navigator.userAgent);
    if (location.pathname.startsWith("/player/watch/")) return;
    // A page opens before its content has loaded. Take its main control as soon
    // as that appears, or whatever is there once the page has gone quiet.
    const main = tvDevice || gamepad ? document.getElementById("browse-content") : null;
    let settle: ReturnType<typeof setTimeout> | undefined;
    const claim = () => {
      if (document.activeElement !== main || main?.hasAttribute("data-restoring-focus")) return;
      focusBrowseContent(false);
      clearTimeout(settle);
      settle = setTimeout(() => { if (document.activeElement === main) focusBrowseContent(); }, CONTENT_SETTLE_MS);
    };
    const observer = main ? new MutationObserver(claim) : null;
    if (main) observer?.observe(main, {childList:true, subtree:true});
    if (main) claim();
    return () => { observer?.disconnect(); clearTimeout(settle); };
  }, [location.key, location.pathname, gamepad]);
  return null;
}

export function BrowseNavigationSupport() {
  const location = useLocation();
  const navigate = useNavigate();
  const gamepad = useGamepadNavigation();
  useEffect(installRemoteInput, []);
  useEffect(installCardRemote, []);
  useEffect(() => {
    const tvDevice = isTelevision(navigator.userAgent);
    // Watch has its own transport shortcuts and back action.
    if (location.pathname.startsWith("/player/watch/")) return;
    const titleActionOrigins = new WeakMap<Element, HTMLElement>();
    const headerOrigins = new WeakMap<HTMLElement, HTMLElement>();
    let fallbackOrigin: HTMLElement | undefined;
    const clearFallback = () => { fallbackOrigin = undefined; };
    const onFocus = (event: FocusEvent) => {
      const origin = fallbackOrigin;
      const target = event.target;
      clearFallback();
      if (!origin || !(target instanceof HTMLElement) || !target.matches(skipLink)) return;
      // The WebView can move focus itself after an unhandled direction key.
      // Restore focus without interfering with the key's default scrolling.
      if (origin === document.body) target.blur();
      else origin.focus({preventScroll:true});
    };
    const onKey = (event: KeyboardEvent) => {
      clearFallback();
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      const television = tvDevice || usingGamepad();
      const current = document.activeElement instanceof HTMLElement ? document.activeElement : document.body;
      const sidebar = document.querySelector(".sidebar");
      const inMenu = !!sidebar?.contains(current);
      if (television && isTelevisionBackKey(event)) {
        const profile = document.querySelector<HTMLDetailsElement>(".browse-profile[open]");
        if (profile) {
          event.preventDefault();
          profile.open = false;
          profile.querySelector("summary")?.focus();
          return;
        }
        const queueClose = document.querySelector<HTMLButtonElement>(".studio-queue.open .studio-close-queue");
        if (queueClose) {
          event.preventDefault();
          queueClose.click();
          return;
        }
        const home = location.pathname.replace(/\/$/, "") === "/player";
        if (home && sidebar && !inMenu) {
          event.preventDefault();
          currentMenuLink(sidebar)?.focus();
          return;
        }
        if (!home && inMenu) {
          event.preventDefault();
          focusBrowseContent();
          return;
        }
        if (location.pathname.replace(/\/$/, "") !== "/player") {
          const canGoBack = (window.history.state?.idx ?? 0) > 0;
          // Nobody is signed in, so Home would only lead back here: leave this to the app around the page.
          if (!canGoBack && location.pathname.replace(/\/$/, "") === "/player/sign-in") return;
          event.preventDefault();
          if (canGoBack) navigate(-1);
          else navigate("/player");
        }
        return;
      }
      if (editing(current) && (!television || !["ArrowDown","ArrowUp"].includes(event.key) && !leavesField(current, event.key))) return;
      const nav = current.closest(".nav-more-menu") ? null : current.closest(".nav-list");
      if (!television && nav && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        // Links in the More menu are reached through its own button.
        const links = Array.from(nav.querySelectorAll<HTMLElement>(":scope > a, :scope > .nav-more > summary"));
        const index = links.indexOf(current);
        const next = event.key === "Home" ? 0 : event.key === "End" ? links.length - 1 : Math.max(0, Math.min(links.length - 1, index + (event.key === "ArrowLeft" ? -1 : 1)));
        event.preventDefault(); links[next]?.focus(); links[next]?.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      if (!television && moveBetweenCards(event, current)) return;
      if (!television || !["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(event.key)) return;
      // Closed menus and offscreen vertical rows do not steal focus. Horizontal
      // shelf items can still be selected and scrolled into view with a remote.
      const profile = current.closest(".browse-profile[open]");
      const verticalMenu = sidebar && getComputedStyle(sidebar.querySelector(".nav-list") ?? sidebar).flexDirection === "column";
      if (!profile && inMenu && verticalMenu && event.key === "ArrowRight") {
        event.preventDefault();
        focusBrowseContent();
        return;
      }
      const modal = current.closest('dialog[open],[role=dialog],.title-preview:not(.title-page)') ??
        Array.from(document.querySelectorAll<HTMLElement>('dialog[open],[role=dialog][aria-modal="true"]'))
          .filter(item => item.getClientRects().length && !item.closest('[hidden],[inert]')).pop();
      const scope = profile ?? modal ??
        (inMenu && verticalMenu ? sidebar : document);
      const card = current.closest('[data-browse-card]');
      const origin = card?.querySelector<HTMLElement>('[data-browse-primary]') ?? current;
      const headerOrigin = headerOrigins.get(current);
      if (headerOrigin?.isConnected && (event.key === "ArrowLeft" || event.key === "ArrowDown")) {
        event.preventDefault();
        headerOrigin.focus({preventScroll: true});
        headerOrigin.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      const shelf = current.closest("[data-browse-rail]");
      if (shelf && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        const shelfItems = Array.from(shelf.querySelectorAll<HTMLElement>(controls))
          .filter(item => !item.matches('[data-browse-details]') && visible(item));
        const next = directionalTarget(origin, shelfItems, event.key) ??
          (event.key === "ArrowLeft" && verticalMenu && sidebar && scope === document ? currentMenuLink(sidebar) : undefined);
        event.preventDefault();
        next?.focus({preventScroll:true});
        next?.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      const grid = current.closest(".recent-grid .expandable-grid");
      if (grid && origin.matches("[data-browse-primary]") && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        const tiles = Array.from(grid.querySelectorAll<HTMLElement>("[data-browse-primary]")).filter(visible);
        let next = directionalTarget(origin, tiles, event.key);
        if (!next && event.key === "ArrowRight") {
          const index = tiles.indexOf(origin);
          if (index >= 0) next = tiles[index + 1];
          if (!next) {
            next = grid.closest(".recent-grid")?.querySelector<HTMLElement>(".shelf-heading a") ?? undefined;
            if (next) headerOrigins.set(next, origin);
          }
        } else if (!next && sidebar && !modal) next = currentMenuLink(sidebar) ?? undefined;
        event.preventDefault();
        next?.focus({preventScroll:true});
        next?.scrollIntoView?.({block:"nearest",inline:"nearest"});
        return;
      }
      const candidates = Array.from(scope.querySelectorAll<HTMLElement>(controls)).filter(item => !item.matches('[data-browse-details]') && visible(item));
      const content = sidebar && !inMenu ? candidates.filter(item => !sidebar.contains(item)) : candidates;
      // Keep moving through a horizontal TV menu when its next link is clipped
      // by the scroll area and the account button is closer on screen.
      const horizontalMenu = nav && (event.key === "ArrowLeft" || event.key === "ArrowRight")
        && getComputedStyle(nav).flexDirection === "row";
      const menuTarget = horizontalMenu
        ? directionalTarget(current, candidates.filter(item => nav.contains(item)), event.key)
        : undefined;
      const title = current.closest(".title-preview");
      const vertical = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
      let rowTarget: HTMLElement | undefined;
      const group = title && vertical ? titleGroups.findIndex(selector => current.closest(selector)) : -1;
      if (title && group >= 0) {
        const inGroup = (selector: string) => content.filter(item => item.closest(selector) && title.contains(item));
        // Actions and versions can wrap onto a second line, so finish the group first.
        rowTarget = directionalTarget(current, inGroup(titleGroups[group]), event.key);
        for (let index = group + vertical; !rowTarget && index >= 0 && index < titleGroups.length; index += vertical) {
          const rowItems = inGroup(titleGroups[index]);
          if (titleGroups[index] === ".preview-actions") {
            const origin = titleActionOrigins.get(title);
            rowTarget = origin && rowItems.includes(origin) ? origin : rowItems.find(item => item.matches(".primary-button"));
            titleActionOrigins.delete(title);
          } else if (titleGroups[index] === ".version-list") {
            rowTarget = rowItems.find(item => item.getAttribute("aria-pressed") === "true");
          }
          rowTarget ??= directionalTarget(current, rowItems, event.key);
        }
        if (rowTarget && current.closest(".preview-actions") && !rowTarget.closest(".preview-actions")) titleActionOrigins.set(title, current);
      }
      // The page itself holds focus while it loads, or when it has no main control.
      const holding = current.id === "browse-content" && event.key !== "ArrowLeft";
      const next = current === document.body || holding || modal && !modal.contains(current) ? content[0] :
        rowTarget ?? menuTarget ?? episodeTarget(origin, content, event.key) ?? columnTarget(origin, content, event.key) ?? homeRowTarget(origin, content, event.key) ?? verticalGridTarget(origin, content, event.key) ?? directionalTarget(origin, content, event.key) ??
        // The way out of the keyboard, also when nothing found is level with this key.
        (event.key === "ArrowRight" && current.closest(".tv-keyboard") ? content.find(item => !item.closest(".tv-keyboard")) : undefined) ??
        (!modal && !inMenu && sidebar && (verticalMenu ? event.key === "ArrowLeft" : event.key === "ArrowUp") ? currentMenuLink(sidebar) : undefined);
      if (next) { event.preventDefault(); next.focus({preventScroll:true}); revealFocused(next); }
      else if (modal || profile) event.preventDefault();
      else fallbackOrigin = current;
    };
    document.addEventListener("keydown", onKey);
    if (tvDevice || gamepad) {
      document.addEventListener("focusin", onFocus);
      document.addEventListener("keyup", clearFallback);
    }
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("focusin", onFocus);
      document.removeEventListener("keyup", clearFallback);
    };
  }, [location.pathname, navigate, gamepad]);
  return null;
}
