import { applyLanguage } from "@volt/web-foundation";
import { afterEach, expect, it } from "vitest";
import { plainPlaybackError } from "./player/labels";
import { episodeWords, shelfName } from "./server-words";

afterEach(() => applyLanguage("en"));

it("translates the shelf names and season numbers the server sends in English", async () => {
  expect([shelfName("New Releases"), shelfName("Because You Watched Tidewatch"), episodeWords("Season 2 · Episode 5")])
    .toEqual(["New Releases", "Because You Watched Tidewatch", "Season 2 · Episode 5"]);
  await applyLanguage("de");
  expect(shelfName("New Releases")).toBe("Neuerscheinungen");
  expect(shelfName("Because You Watched Tidewatch")).toBe("Weil du „Tidewatch“ gesehen hast");
  expect(episodeWords("Season 2 · Episode 5")).toBe("Staffel 2 · Folge 5");
  expect([shelfName("Drama"), episodeWords("The Season Finale"), episodeWords(null)]).toEqual(["Drama", "The Season Finale", ""]);
});

it("still recognises why playback failed when another language is showing", async () => {
  await applyLanguage("de");
  expect(plainPlaybackError("This video stopped because the server stopped sending it. Check that Volt is still running, then try again."))
    .toBe("Dein Server sendet dieses Video nicht mehr. Prüfe, ob VOLT noch läuft.");
});
