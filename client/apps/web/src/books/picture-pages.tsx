import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { t } from "@volt/web-foundation";
import { pageLocator, pagePlace } from "./place";
import type { PagesProps } from "./reader";

/** Moving through a book with numbered pages, for comics and PDF files. */
export function useNumberedPages({ progress, onPlace, onEdge, commands }: PagesProps, count: number, contentsPage: (index: number) => Promise<number | null> = async () => null) {
  const [page, setPage] = useState(() => pagePlace(progress, Math.max(1, count)).section);
  const opening = useRef(true);
  useEffect(() => {
    if (!count) return;
    const last = page === count - 1;
    onPlace({ locator: pageLocator({ section: page, offset: 0 }), fraction: last ? 1 : page / count, finished: last, label: t("Page {page} of {count}", { page: page + 1, count }) }, !opening.current);
    opening.current = false;
  }, [page, count]);
  const go = (next: number) => setPage(Math.min(count - 1, Math.max(0, next)));
  const step = (direction: 1 | -1) => page + direction < 0 || page + direction >= count ? onEdge(direction) : go(page + direction);
  useImperativeHandle(commands, () => ({
    next: () => step(1), previous: () => step(-1),
    goToFraction: fraction => go(Math.floor(fraction * count)),
    goToContents: index => { void contentsPage(index).then(target => { if (target !== null) go(target); }).catch(() => {}); },
    goToProgress: saved => go(pagePlace(saved, count).section),
    follow: () => false,
  }));
  return page;
}

export function ComicPages(props: PagesProps) {
  const { sections, book } = props.opened;
  const page = useNumberedPages(props, sections.length);
  // The next picture is ready before it is asked for.
  useEffect(() => { if (sections[page + 1]) new Image().src = sections[page + 1].url; }, [page, sections]);
  return <img className="reader-picture" key={page} src={sections[page].url} alt={t("{title}, page {page}", { title: book.title, page: page + 1 })} onError={props.onError} />;
}
