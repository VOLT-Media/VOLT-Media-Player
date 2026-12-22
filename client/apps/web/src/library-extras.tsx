import { t } from "@volt/web-foundation";
import { useEffect, useRef, type RefObject } from "react";
import { BrowseArtwork, BrowseShelf } from "./browse";
import "./library-extras.css";

export type ExternalVideo = { id: string; title: string; url: string };

/** YouTube's own 16:9-cropped thumbnail for a validated 11-character video id. */
export function youtubeThumbnail(id: string) {
  return `https://i.ytimg.com/vi/${encodeURIComponent(id)}/hqdefault.jpg`;
}

/** Library YouTube links as a row of landscape cards that a remote can focus. */
export function YouTubeShelf({ videos }: { videos: ExternalVideo[] }) {
  if (videos.length === 0) return null;
  return <BrowseShelf title={t("YouTube videos")}>
    {videos.map((video) => <a key={video.id} className="browse-title youtube-card" href={video.url}
      target="_blank" rel="noreferrer" aria-label={t("{title} (opens on YouTube)", { title: video.title })}>
      <BrowseArtwork url={youtubeThumbnail(video.id)} title={video.title} />
      <div className="browse-caption">
        <strong>{video.title}</strong>
        <span>YouTube</span>
      </div>
    </a>)}
  </BrowseShelf>;
}

/** Cards this close to the end of the grid ask for the next batch when they gain focus. */
export const LOAD_AHEAD_CARDS = 12;

/**
 * Loads the next batch when the end of the grid scrolls near the viewport, or when
 * remote focus reaches the last rows (D-pad focus can move before any scroll happens).
 */
export function InfiniteLoader({ hasMore, loading, failed, onLoadMore, scope }: {
  hasMore: boolean; loading: boolean; failed: boolean; onLoadMore: () => void;
  scope: RefObject<HTMLElement | null>;
}) {
  const sentinel = useRef<HTMLDivElement>(null);
  const request = useRef(onLoadMore);
  request.current = onLoadMore;
  const ready = hasMore && !loading && !failed;

  useEffect(() => {
    const node = sentinel.current;
    if (!ready || !node || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) request.current();
    }, { rootMargin: "0px 0px 800px 0px" });
    observer.observe(node);
    return () => observer.disconnect();
  }, [ready]);

  useEffect(() => {
    const root = scope.current;
    if (!ready || !root) return;
    const loadNear = (target: Element | null) => {
      const card = target?.closest?.(".browse-title");
      if (!card) return;
      const cards = Array.from(root.querySelectorAll(".library-catalog-grid .browse-title"));
      const index = cards.indexOf(card);
      if (index >= 0 && index >= cards.length - LOAD_AHEAD_CARDS) request.current();
    };
    const onFocus = (event: FocusEvent) => loadNear(event.target as Element | null);
    // Focus may have reached the last rows while the previous batch was still loading.
    loadNear(document.activeElement);
    root.addEventListener("focusin", onFocus);
    return () => root.removeEventListener("focusin", onFocus);
  }, [ready, scope]);

  return <div ref={sentinel} className="infinite-loader">
    {loading ? <p role="status">{t("Loading more titles…")}</p> : null}
    {failed ? <p role="alert">{t("More titles could not load.")} <button className="secondary-button" onClick={onLoadMore}>{t("Try again")}</button></p> : null}
  </div>;
}
