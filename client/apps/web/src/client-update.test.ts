import { describe, expect, it } from "vitest";
import { entryScript, shouldReload } from "./client-update";

describe("client updates", () => {
  it("reads the page's main script", () => {
    expect(entryScript('<script type="module" crossorigin src="/player/assets/index-B5.js"></script>')).toBe("/player/assets/index-B5.js");
  });
  it("reloads for a new client, but never during a video", () => {
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-B.js", "/player/home")).toBe(true);
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-A.js", "/player/home")).toBe(false);
    expect(shouldReload("/player/assets/index-A.js", "/player/assets/index-B.js", "/player/watch/movie:1")).toBe(false);
  });
});
