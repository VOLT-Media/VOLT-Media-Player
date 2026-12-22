import { afterEach, expect, it } from "vitest";
import { applyFlexGaps, hasMatch } from "./layout-support";

afterEach(() => document.body.replaceChildren());
const margins = (selector: string) => Array.from(document.querySelectorAll<HTMLElement>(selector), item => item.style.marginRight);

it("spaces items without a gap after the last or beside hidden ones, however often it runs", () => {
  document.body.innerHTML = '<div style="display:flex;column-gap:10px;flex-direction:row"><i></i><i style="margin-right:5px"></i><i style="display:none"></i><i></i></div>';
  const row = document.querySelector("div")!;
  applyFlexGaps([row]);
  applyFlexGaps([row]);
  expect(margins("i")).toEqual(["10px", "15px", "", ""]);
});

it("gives margins back when the gap no longer applies", () => {
  document.body.innerHTML = '<div style="display:flex;column-gap:10px;flex-direction:row"><i style="margin-right:5px"></i><i></i></div>';
  const row = document.querySelector("div")!;
  applyFlexGaps([row]);
  row.style.display = "block";
  applyFlexGaps([row]);
  expect(margins("i")).toEqual(["5px", ""]);
});

it("answers :has() conditions", () => {
  document.body.innerHTML = "<p><b></b></p><hr>";
  const paragraph = document.querySelector("p")!;
  expect(hasMatch(paragraph, "b")).toBe(true);
  expect(hasMatch(paragraph, "> i")).toBe(false);
  expect(hasMatch(paragraph, "+ hr")).toBe(true);
});
