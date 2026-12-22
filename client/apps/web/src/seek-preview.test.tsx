import { render, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SeekThumbnail } from "./seek-preview";
import type { VoltRuntimeLike } from "./runtime/module";

afterEach(() => vi.unstubAllGlobals());

it("loads artwork lazily, reuses a sprite and cancels an obsolete tile request", async () => {
  const tiles = { status:"READY", thumbnailWidthPx:320, thumbnailHeightPx:180, tileColumns:2, tileRows:2,
    intervalMs:10000, thumbnailCount:8, tileCount:2, tileUrlTemplate:"/artifacts/trickplay/source/320/{tileIndex}.jpg" };
  const fetch = vi.fn<typeof window.fetch>().mockResolvedValueOnce(new Response(JSON.stringify({data:{trickplayTiles:tiles}})))
    .mockImplementation(() => new Promise(() => {}));
  vi.stubGlobal("fetch", fetch);
  const runtime = {authSnapshot: () => ({access_token: "test"})} as unknown as VoltRuntimeLike;
  const view = (positionMs: number | null) => <SeekThumbnail itemId="one" sourceId="source" positionMs={positionMs} runtime={runtime} />;
  const { rerender } = render(view(null));
  expect(fetch).not.toHaveBeenCalled();
  rerender(view(10000));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  const first = fetch.mock.calls[1];
  expect(first[0]).toMatch(/\/0\.jpg$/);
  rerender(view(20000));
  expect(fetch).toHaveBeenCalledTimes(2);
  rerender(view(50000));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(3));
  expect(first[1]?.signal?.aborted).toBe(true);
  expect(fetch.mock.calls[2][0]).toMatch(/\/1\.jpg$/);
});
