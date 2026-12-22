import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { firstVisible, layOut, pageOfFragment, pageOfText, showPage, themeColors, type Appearance, type Layout } from "./epub-layout";
import { pageLocator, pagePlace, sectionAt, sectionFraction } from "./place";
import type { PagesProps } from "./reader";

/** Where to go once a page file has been laid out. */
type Target = { offset: number } | { within: number } | { fragment: string } | "end";

/**
 * Shows an EPUB one screen at a time. The page files are not trusted: they sit in a
 * sandbox that runs no scripts, and every touch and key goes to the reader instead.
 */
export function EpubPages({ opened, progress, appearance, onPlace, onError, onEdge, commands }: PagesProps & { appearance: Appearance }) {
  const { sections, contents } = opened;
  const first = useRef(pagePlace(progress, sections.length));
  const [section, setSection] = useState(first.current.section);
  const target = useRef<Target>({ offset: first.current.offset });
  const frame = useRef<HTMLIFrameElement>(null);
  const layout = useRef<Layout | null>(null);
  const at = useRef(0);
  const latest = useRef({ appearance, onPlace, section });
  latest.current = { appearance, onPlace, section };
  const [ready, setReady] = useState(false);

  const page = () => frame.current?.contentDocument ?? null;

  function report(moved: boolean) {
    const shown = page(), current = layout.current;
    if (!shown || !current) return;
    const { section } = latest.current;
    const last = section === sections.length - 1 && at.current === current.pages - 1;
    latest.current.onPlace({
      locator: pageLocator({ section, offset: at.current ? firstVisible(shown) : 0 }),
      // The start of a screen has been reached, not read. The last screen ends the book.
      fraction: last ? 1 : sectionFraction(sections, section, at.current / current.pages), finished: last,
    }, moved);
  }

  function turnTo(index: number, moved = true) {
    const shown = page();
    if (!shown || !layout.current) return;
    at.current = index;
    showPage(shown, layout.current, index);
    report(moved);
  }

  function open(next: number, to: Target) {
    target.current = to;
    if (next !== latest.current.section) { setReady(false); layout.current = null; setSection(next); return; }
    arrive(true);
  }

  function arrive(moved: boolean) {
    const shown = page(), current = layout.current, to = target.current;
    if (!shown || !current) return;
    const index = to === "end" ? current.pages - 1
      : "fragment" in to ? pageOfFragment(shown, current, to.fragment)
      : "within" in to ? Math.min(current.pages - 1, Math.floor(to.within * current.pages))
      : pageOfText(shown, current, to.offset);
    turnTo(index, moved);
  }

  function measure() {
    const shown = page(), node = frame.current;
    if (!shown?.documentElement || !node?.clientWidth) return false;
    layout.current = layOut(shown, latest.current.appearance, node.clientWidth, node.clientHeight);
    return true;
  }

  const opening = useRef(true);
  async function loaded() {
    const node = frame.current, shown = page();
    // A new frame first reports its empty page.
    if (!node || !shown?.documentElement || shown.URL === "about:blank") return;
    if (shown.contentType === "text/plain" || !shown.body && !shown.querySelector("svg")) { onError(); return; }
    if (!measure()) return;
    // Fonts from the book change where lines break.
    await Promise.race([shown.fonts?.ready, new Promise(done => setTimeout(done, 1500))]);
    if (page() !== shown || !measure()) return;
    arrive(!opening.current);
    opening.current = false;
    setReady(true);
  }

  /** Keeps the same text on screen when its size or the window changes. */
  function reflow() {
    const shown = page();
    if (!shown || !layout.current) return;
    const offset = at.current ? firstVisible(shown) : 0;
    if (measure()) turnTo(pageOfText(shown, layout.current, offset), false);
  }
  useEffect(reflow, [appearance]);
  useEffect(() => {
    if (!frame.current || typeof ResizeObserver === "undefined") return;
    let timer = 0;
    const observer = new ResizeObserver(() => { window.clearTimeout(timer); timer = window.setTimeout(reflow, 120); });
    observer.observe(frame.current);
    return () => { observer.disconnect(); window.clearTimeout(timer); };
  }, [section]);

  const step = (direction: 1 | -1) => {
    const current = layout.current;
    if (!current) return;
    const next = at.current + direction;
    if (next >= 0 && next < current.pages) turnTo(next);
    else if (section + direction >= 0 && section + direction < sections.length) open(section + direction, direction > 0 ? { offset: 0 } : "end");
    else onEdge(direction);
  };
  useImperativeHandle(commands, () => ({
    next: () => step(1), previous: () => step(-1),
    goToFraction: fraction => { const place = sectionAt(sections, fraction); open(place.section, { within: place.within }); },
    goToContents: index => { const entry = contents[index]; if (entry) open(entry.section, entry.fragment ? { fragment: entry.fragment } : { offset: 0 }); },
    goToProgress: saved => { const place = pagePlace(saved, sections.length); open(place.section, { offset: place.offset }); },
    follow: (x, y) => {
      const shown = page(), box = frame.current?.getBoundingClientRect();
      const link = box && shown?.elementFromPoint(x - box.left, y - box.top)?.closest("a[href]");
      if (!shown || !link) return false;
      let address: URL;
      try { address = new URL(link.getAttribute("href")!, shown.URL); } catch { return false; }
      const index = sections.findIndex(item => new URL(item.url, location.href).pathname === address.pathname);
      if (index >= 0) open(index, address.hash ? { fragment: decodeURIComponent(address.hash.slice(1)) } : { offset: 0 });
      // A footnote must never take the person out of the book without notice.
      else if (/^https?:$/.test(address.protocol) && address.origin !== location.origin) window.open(address.href, "_blank", "noopener,noreferrer");
      return true;
    },
  }));

  // A new frame for each page file, because a frame that moves on adds a step to the browser's history.
  return <iframe key={section} ref={frame} className="reader-frame" title={opened.book.title} tabIndex={-1} sandbox="allow-same-origin" data-ready={ready}
    style={{ background: themeColors(appearance.theme)[0] }} src={sections[section].url} onLoad={() => void loaded()} />;
}
