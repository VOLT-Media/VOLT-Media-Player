import { foldText } from "@volt/web-foundation";
import { describe, expect, it } from "vitest";

// The same cases as the server's text_search.rs, so that both find the same names.
describe("comparing typed text with names", () => {
  it.each([
    ["Amélie", "amelie"],
    ["AMÉLIE", "amélie"],
    ["Ame\u0301lie", "Amélie"],
    ["Ocean’s Eleven", "oceans eleven"],
    ["Ocean's Eleven", "ocean’s eleven"],
    ["Çoğunluk", "cogunluk"],
    ["Kød & Æbler", "kod & aebler"],
    ["Zimna wojna: Łódź", "zimna wojna: lodz"],
    ["Straße", "STRASSE"],
    ["İstanbul", "istanbul"],
    ["ΟΔΟΣ", "οδοσ"],
  ])("finds %s by typing %s", (name, typed) => expect(foldText(name)).toBe(foldText(typed)));

  it("keeps marks that make another letter", () => {
    expect(foldText("ガ")).not.toBe(foldText("カ"));
    expect(foldText("千と千尋の神隠し")).toBe("千と千尋の神隠し");
  });
});
