import { msg, t } from "@volt/web-foundation";
import { useEffect, useRef, useState } from "react";
import type { PlayerChapter } from "./runtime/module";

// "Skip intro" / "Skip credits" from the server's Jellyfin-compatible media
// segments (chapters or audio shared between episodes of a season).

export type MediaSegment = { type: "Intro" | "Outro" | "Recap" | "Preview" | "Commercial" | "Unknown"; startMs: number; endMs: number };

const TICKS_PER_MS = 10_000;
const CHAPTER_TYPES: Record<string, MediaSegment["type"]> = {
  intro: "Intro", opening: "Intro", recap: "Recap", credits: "Outro", "end credits": "Outro",
};

/** Files that name their chapters need no detection. */
export function chapterSegments(chapters: PlayerChapter[]): MediaSegment[] {
  return chapters.flatMap(({ title, startPositionMs, endPositionMs }) => {
    const type = CHAPTER_TYPES[title?.trim().toLowerCase() ?? ""];
    return type && endPositionMs !== null ? [{ type, startMs: startPositionMs, endMs: endPositionMs }] : [];
  });
}
/** Hide the button in the last second of a segment: it would only flash. */
const END_GRACE_MS = 1_000;
/** A season's first request starts detection, which takes a second or two per
 * episode. Ask again soon enough to offer the intro that is already playing. */
const RETRY_AFTER_MS = [5_000, 10_000, 15_000, 30_000];

type SegmentDto = { Type: string; StartTicks: number; EndTicks: number };

export async function loadMediaSegments(itemId: string, accessToken: string): Promise<MediaSegment[]> {
  const response = await fetch(`/MediaSegments/${encodeURIComponent(itemId)}?includeSegmentTypes=Intro,Outro,Recap,Preview,Commercial`, {
    credentials: "same-origin",
    headers: { authorization: `Bearer ${accessToken}` },
  });
  if (!response.ok) return [];
  const body = (await response.json()) as { Items?: SegmentDto[] };
  return (body.Items ?? []).map(item => ({
    type: item.Type as MediaSegment["type"],
    startMs: Math.round(item.StartTicks / TICKS_PER_MS),
    endMs: Math.round(item.EndTicks / TICKS_PER_MS),
  })).filter(segment => segment.endMs > segment.startMs);
}

export function useMediaSegments(itemId: string | null | undefined, accessToken: string | null | undefined): MediaSegment[] {
  const [segments, setSegments] = useState<MediaSegment[]>([]);
  useEffect(() => {
    setSegments([]);
    if (!itemId || !accessToken) return;
    let active = true;
    const load = () => loadMediaSegments(itemId, accessToken)
      .then(found => { if (active) setSegments(found); return found; })
      .catch(() => [] as MediaSegment[]);
    let timer: number | undefined;
    const ask = async (retry: number) => {
      const found = await load();
      const delay = RETRY_AFTER_MS[retry];
      if (active && found.length === 0 && delay !== undefined) timer = window.setTimeout(() => void ask(retry + 1), delay);
    };
    void ask(0);
    return () => { active = false; if (timer !== undefined) window.clearTimeout(timer); };
  }, [itemId, accessToken]);
  return segments;
}

export function activeSkippableSegment(segments: MediaSegment[], positionMs: number): MediaSegment | null {
  return segments.find(segment =>
    segment.type !== "Unknown" && positionMs >= segment.startMs && positionMs < segment.endMs - END_GRACE_MS) ?? null;
}

const LABELS: Record<MediaSegment["type"], string> = {
  Intro: msg("Skip intro"), Outro: msg("Skip credits"), Recap: msg("Skip recap"), Preview: msg("Skip preview"), Commercial: msg("Skip ad"), Unknown: msg("Skip"),
};

export function SkipSegmentButton({ segments, positionMs, durationMs, hasNext, nextLabel = t("Next episode"), onSeek, onPlayNext, autoFocus = false }: {
  segments: MediaSegment[];
  positionMs: number;
  durationMs: number | null;
  hasNext: boolean;
  nextLabel?: string;
  onSeek: (positionMs: number) => void;
  onPlayNext: () => void;
  /** TVs: give the button focus so OK skips. */
  autoFocus?: boolean;
}) {
  const segment = activeSkippableSegment(segments, positionMs);
  const button = useRef<HTMLButtonElement>(null);
  const segmentKey = segment ? `${segment.type}-${segment.startMs}` : null;
  useEffect(() => {
    if (segmentKey && autoFocus) button.current?.focus({ preventScroll: true });
  }, [segmentKey, autoFocus]);
  if (!segment) return null;
  // Credits that run to the end: go straight to the next episode when there is one.
  const runsToEnd = durationMs !== null && segment.endMs >= durationMs - 2_000;
  const label = segment.type === "Outro" && runsToEnd && hasNext ? nextLabel : t(LABELS[segment.type]);
  return (
    <button
      ref={button}
      type="button"
      className="watch-skip-segment"
      data-segment-type={segment.type}
      onClick={event => {
        event.stopPropagation();
        if (segment.type === "Outro" && runsToEnd && hasNext) onPlayNext();
        else onSeek(segment.endMs);
      }}
    >
      {label}
    </button>
  );
}
