import { describe, expect, it } from "vitest";
import { entryScript, shouldReload } from "./client-update";

describe("client updates", () => {
  it("reads the page's main script", () => {
    expect(entryScript('<script type="module" crossorigin src="/player/assets/index-B5.js"></script>')).toBe("/player/assets/index-B5.js");
  });
  it("recognises whichever of the two TV builds is running", () => {
    const page = (modern: string, older: string) => `<script type="application/json" id="volt-builds">${JSON.stringify({
      modern: { entry: modern, styles: [] }, older: { entry: older, styles: [] },
    })}</script>`;
    const now = page("/player/assets/index-A.js", "/player/tv-assets/older-A.js");
    expect(entryScript(now, "http://tv.test/player/tv-assets/older-A.js")).toBe("/player/tv-assets/older-A.js");
    expect(entryScript(now, "http://tv.test/player/assets/index-A.js")).toBe("/player/assets/index-A.js");
    expect(entryScript(page("/player/assets/index-B.js", "/player/tv-assets/older-B.js"), "http://tv.test/player/tv-assets/older-A.js")).toBe("/player/assets/index-B.js");
  });
  it("reloads for a new client, but never during a video", () => {
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-B.js", "/player/home")).toBe(true);
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-A.js", "/player/home")).toBe(false);
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-B.js", "/player/watch/movie:1")).toBe(false);
  });
});
