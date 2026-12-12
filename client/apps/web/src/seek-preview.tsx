import { useEffect, useState } from "react";
import { resolveBrowserEndpoint } from "@volt/web-foundation";
import type { PlayerChapter, VoltRuntimeLike } from "./runtime/module";

export function chapterSkipAction(chapters: PlayerChapter[], position: number) {
  const labels: Record<string, string> = { intro: "Skip intro", recap: "Skip recap", credits: "Skip credits", "end credits": "Skip credits" };
  const chapter = chapters.find(chapter => chapter.startPositionMs <= position && chapter.endPositionMs !== null && position < chapter.endPositionMs);
  const label = labels[chapter?.title?.trim().toLowerCase() ?? ""];
  return chapter && label && chapter.endPositionMs !== null ? { label, endMs: chapter.endPositionMs } : null;
}

export type TrickplayTiles = {
  status: string; thumbnailWidthPx: number; thumbnailHeightPx: number;
  tileColumns: number; tileRows: number; intervalMs: number; thumbnailCount: number;
  tileCount: number; tileUrlTemplate: string;
};

const tilesQuery = `query SeekPreview($itemId: String!, $sourceId: String!, $width: Int!) {
  trickplayTiles(itemId: $itemId, mediaSourceId: $sourceId, width: $width) {
    status thumbnailWidthPx thumbnailHeightPx tileColumns tileRows intervalMs thumbnailCount tileCount tileUrlTemplate
  }
}`;

export function SeekThumbnail({ itemId, sourceId, positionMs, runtime }: {
  itemId: string; sourceId?: string; positionMs: number | null; runtime: VoltRuntimeLike;
}) {
  const key = itemId + "/" + sourceId;
  const [requestedKey, setRequestedKey] = useState<string>();
  const [manifest, setManifest] = useState<{ key: string; tiles: TrickplayTiles }>();
  const [image, setImage] = useState<{ path: string; url: string }>();
  useEffect(() => {
    if (positionMs !== null && sourceId) setRequestedKey(key);
  }, [key, sourceId, positionMs]);
  useEffect(() => {
    const token = runtime.authSnapshot().access_token;
    if (!sourceId || requestedKey !== key || !token) return;
    // The WASM runtime serializes its commands. Optional artwork must never delay a decoder seek.
    const abort = new AbortController();
    void fetch(resolveBrowserEndpoint() + "/graphql", {
      method: "POST", signal: abort.signal, credentials: "include",
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + token },
      body: JSON.stringify({ query: tilesQuery, variables: { itemId, sourceId, width: 320 } }),
    }).then(async response => {
      if (!response.ok) return;
      const result = await response.json() as { data?: { trickplayTiles?: TrickplayTiles } };
      const tiles = result.data?.trickplayTiles;
      if (!abort.signal.aborted && tiles?.status === "READY" && tiles.intervalMs > 0 && tiles.thumbnailCount > 0 &&
          tiles.tileColumns > 0 && tiles.tileRows > 0 && tiles.thumbnailWidthPx > 0 && tiles.thumbnailHeightPx > 0) {
        setManifest({ key, tiles });
      }
    }).catch(() => {});
    return () => abort.abort();
  }, [runtime, itemId, sourceId, key, requestedKey]);

  const tiles = manifest?.key === key ? manifest.tiles : undefined;
  const index = tiles && positionMs !== null ? Math.min(tiles.thumbnailCount - 1, Math.floor(positionMs / tiles.intervalMs)) : -1;
  const tile = tiles && index >= 0 ? Math.floor(index / (tiles.tileRows * tiles.tileColumns)) : -1;
  const path = tiles && tile >= 0 && tile < tiles.tileCount ? tiles.tileUrlTemplate.replace("{tileIndex}", String(tile)) : null;
  useEffect(() => {
    if (!path || !/^\/artifacts\/trickplay\/[\w-]+\/\d+\/\d+\.jpg$/.test(path)) return;
    const token = runtime.authSnapshot().access_token;
    if (!token) return;
    const abort = new AbortController();
    let url: string | undefined;
    void fetch(resolveBrowserEndpoint() + path, {
      signal: abort.signal, headers: { Authorization: "Bearer " + token }, credentials: "include",
    }).then(async response => {
      if (!response.ok) return;
      const blob = await response.blob();
      if (abort.signal.aborted) return;
      url = URL.createObjectURL(blob);
      setImage({ path, url });
    }).catch(() => {});
    return () => { abort.abort(); if (url) URL.revokeObjectURL(url); };
  }, [path, runtime]);
  if (!tiles || !image || image.path !== path || index < 0) return null;
  const column = index % tiles.tileColumns;
  const row = Math.floor(index / tiles.tileColumns) % tiles.tileRows;
  return <span aria-hidden="true" className="watch-seek-thumbnail" style={{
    aspectRatio: tiles.thumbnailWidthPx + "/" + tiles.thumbnailHeightPx,
    backgroundImage: "url(" + image.url + ")",
    backgroundSize: tiles.tileColumns * 100 + "% " + tiles.tileRows * 100 + "%",
    backgroundPosition: (column * 100 / Math.max(1, tiles.tileColumns - 1)) + "% " + (row * 100 / Math.max(1, tiles.tileRows - 1)) + "%",
  }} />;
}
