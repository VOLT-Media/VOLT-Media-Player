import { describe, expect, it } from "vitest";
import { isTelevision } from "./player-controls";

describe("isTelevision", () => {
  it.each([
    ["Vidaa", "Mozilla/5.0 (Linux; VIDAA 7.0; Hisense 65U8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/88.0 Safari/537.36"],
    ["Fire TV", "Mozilla/5.0 (Linux; Android 9; AFTMM Build/PS7285) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36"],
    ["Google TV", "Mozilla/5.0 (Linux; Android 12; Chromecast) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36 GoogleTV"],
    ["webOS", "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/94.0 Safari/537.36 WebAppManager"],
    ["Tizen", "Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.5) AppleWebKit/537.36 (KHTML, like Gecko) Version/6.5 TV Safari/537.36"],
  ])("recognises %s", (_, userAgent) => {
    expect(isTelevision(userAgent)).toBe(true);
  });

  it.each([
    ["Hisense phone", "Mozilla/5.0 (Linux; Android 12; Hisense E50) Chrome/99.0"],
    ["Tizen watch", "Mozilla/5.0 (Tizen 4.0; SAMSUNG SM-R800)"],
    ["desktop Chrome", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0 Safari/537.36"],
    ["iPhone Safari", "Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/19.0 Mobile/15E148 Safari/604.1"],
    ["Android phone", "Mozilla/5.0 (Linux; Android 16; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0 Mobile Safari/537.36"],
  ])("does not treat %s as a TV", (_, userAgent) => {
    expect(isTelevision(userAgent)).toBe(false);
  });
});
