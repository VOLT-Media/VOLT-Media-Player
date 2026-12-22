import postcss from "postcss";
import valueParser from "postcss-value-parser";
import { expect, it } from "vitest";
import { collectLayoutRules, physicalSides, pixels, televisionCss, withoutMath } from "./television-css.mjs";

const convert = async css => (await postcss(televisionCss()).process(css, { from: undefined })).css.replace(/\s+/g, " ").trim();

it("works out sizes for a full-HD television", () => {
  const size = value => pixels(valueParser(value).nodes);
  expect(size("calc(10px + 2 * 3px)")).toBe(16);
  expect(size("clamp(10px, 5vw, 60px)")).toBe(60);
  expect(size("min(50%, 10px)")).toBeNull();
});

it("replaces min, max and clamp, which browsers before Chromium 79 reject", async () => {
  expect(withoutMath("clamp(15px, 2vw, 24px)")).toBe("1.25vw");
  expect(await convert(".a { height: min(100px, 50vh) }")).toBe(".a { height: 100px; height: min(100px, 50vh) }");
});

it("puts sizes that use variables where only older browsers read them, with what follows them", async () => {
  const css = await convert(".a { padding: max(var(--x), 2px); padding-left: 0 }");
  expect(css).toMatch(/@supports not \(width: min\(1px, 2px\)\) \{ \.a \{ padding: var\(--x\); padding-left: 0/);
});

it("writes logical sides as physical ones", () => {
  expect(physicalSides("inset", "1px 2px")).toEqual([["top", "1px"], ["right", "2px"], ["bottom", "1px"], ["left", "2px"]]);
  expect(physicalSides("margin-inline", "auto")).toEqual([["margin-left", "auto"], ["margin-right", "auto"]]);
  expect(physicalSides("margin-left", "0")).toBeNull();
});

it("rewrites selectors that older browsers would drop the whole rule for", async () => {
  expect(await convert(".a:focus-visible { top: 0 }")).toBe(".a:focus { top: 0 }");
  expect(await convert(".a:not(.b, .c) { top: 0 }")).toBe(".a:not(.b):not(.c) { top: 0 }");
  expect(await convert(".a:is(.b, .c) { top: 0 }")).not.toContain(":is(");
  expect(await convert(".a:has(.b) { top: 0 }")).toMatch(/^\.a\[data-tv-has-[0-9a-f]{8}\] /);
});

it("lists what has to be laid out while the page runs", async () => {
  const rules = await collectLayoutRules([{ css: ".row { gap: 4px } .art { aspect-ratio: 16 / 9 } .row:has(> .art) { top: 0 }" }]);
  expect(rules.gap).toEqual([".row"]);
  expect(rules.ratio).toEqual([".art"]);
  expect(rules.has).toEqual([{ attribute: expect.stringMatching(/^data-tv-has-/), subject: ".row", inner: ["> .art"] }]);
});
