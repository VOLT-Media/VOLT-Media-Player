import { useEffect, useMemo, useState } from "react";
import { playerWatchRoute, type PlayerNextUpEntry } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "../runtime/module";

type PlaylistTitle = {
  itemId: string; kind: string; title: string; episodeTitle: string | null; subtitle: string | null;
  posterUrl: string | null; librarySlug: string; titleSlug: string; seasonSlug: string | null; playableRef: string | null;
};
export type Playlist = { id: string; name: string; titles: PlaylistTitle[]; items?: { id: string; itemId: string }[] };
type PlaylistEntry = { id: string; playableRef: string; title: PlaylistTitle };
export type PlaylistQueue = { playlistId: string; name: string; previous: PlaylistEntry | null; next: PlaylistEntry | null };

/** The watch page for one entry. Being in the address, the place in the playlist survives a reload. */
export function playlistWatchRoute(playlistId: string, entryId: string, playableRef: string): string {
  return `${playerWatchRoute(playableRef)}?${new URLSearchParams({ playlist: playlistId, entry: entryId })}`;
}

/** What surrounds an entry. Titles that cannot be played are passed over; null when the entry is gone. */
export function playlistQueue(list: Playlist, entryId: string | null, playableRef: string): PlaylistQueue | null {
  const titles = new Map(list.titles.map(title => [title.itemId, title]));
  const entries = (list.items ?? []).flatMap(({ id, itemId }): PlaylistEntry[] => {
    const title = titles.get(itemId);
    return title?.playableRef ? [{ id, playableRef: title.playableRef, title }] : [];
  });
  const exact = entries.findIndex(entry => entry.id === entryId && entry.playableRef === playableRef);
  const index = exact >= 0 ? exact : entries.findIndex(entry => entry.playableRef === playableRef);
  if (index < 0) return null;
  return { playlistId: list.id, name: list.name, previous: entries[index - 1] ?? null, next: entries[index + 1] ?? null };
}

function nextUpEntry({ playableRef, title }: PlaylistEntry): PlayerNextUpEntry {
  return {
    playableRef, itemKind: title.kind === "EPISODE" ? "EPISODE" : "MOVIE", itemId: title.itemId, libraryId: "",
    librarySlug: title.librarySlug, titleSlug: title.titleSlug, seasonSlug: title.seasonSlug,
    title: title.episodeTitle ? title.title : title.subtitle ?? "", playableTitle: title.episodeTitle ?? title.title,
    subtitle: title.subtitle, posterUrl: title.posterUrl, userData: null, runtimeMs: null,
  };
}

/** Makes "next" follow the playlist, through the same Up next and autoplay that episodes use. */
export function usePlaylistQueue(runtime: VoltRuntimeLike, playlistId: string | null, entryId: string | null, playableRef: string): PlaylistQueue | null {
  const [list, setList] = useState<Playlist | null>(null);
  useEffect(() => {
    if (!playlistId) return;
    let active = true;
    const source = runtime as unknown as { loadSavedList?: (kind: "playlist", id: string) => Promise<{ playlist?: Playlist | null }> };
    // Without the list, the title still plays; it just has nothing after it.
    source.loadSavedList?.("playlist", playlistId).then(
      result => { if (active) setList(result.playlist ?? null); }, () => { if (active) setList(null); },
    );
    return () => { active = false; };
  }, [runtime, playlistId, entryId]);
  const queue = useMemo(() => list && list.id === playlistId ? playlistQueue(list, entryId, playableRef) : null,
    [list, playlistId, entryId, playableRef]);
  const active = queue !== null, next = queue?.next ?? null;
  useEffect(() => {
    if (!active) return;
    runtime.setQueuedNext(playableRef, next ? nextUpEntry(next) : null);
    return () => { runtime.clearQueuedNext(); };
  }, [runtime, playableRef, active, next]);
  return queue;
}
