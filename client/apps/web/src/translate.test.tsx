import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  applyLanguage, currentLanguage, initializeLanguage, languageChoice, loadSavedLanguage, locale, matchLanguage, plural, t,
} from "@volt/web-foundation";
import { LanguageControl, rich, useLanguage, useSavedLanguage } from "@volt/web-ui";

const reply = (data: unknown) => new Response(JSON.stringify({ data }), { headers: { "Content-Type": "application/json" } });
const saved = (language: string | null) => reply({ displayPreferences: { customPrefs: language === null ? [] : [{ key: "language", value: language }] } });
const browserSpeaks = (...languages: string[]) => vi.spyOn(navigator, "languages", "get").mockReturnValue(languages);

beforeEach(() => localStorage.clear());
afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  await applyLanguage("en");
});

it("picks the first browser language VOLT has, whatever its region", () => {
  expect(matchLanguage(["ja-JP", "pt-PT", "de"])).toBe("pt-BR");
  expect(matchLanguage(["es-419"])).toBe("es");
  expect(matchLanguage(["ja"])).toBe("en");
});

it("follows the browser until someone chooses, and remembers the choice on this device", async () => {
  browserSpeaks("de-AT", "en");
  await initializeLanguage();
  expect([currentLanguage(), languageChoice(), t("Settings"), document.documentElement.lang]).toEqual(["de", "", "Einstellungen", "de"]);
  expect(locale()).toBe("de-AT");
  await applyLanguage("fr");
  await initializeLanguage();
  expect([currentLanguage(), languageChoice()]).toEqual(["fr", "fr"]);
  expect(locale()).toBe("fr");
});

it("shows English for text without a translation, without its note", async () => {
  await applyLanguage("es");
  expect(t("Not in any file {name}##note", { name: "Ana" })).toBe("Not in any file Ana");
  expect(t("constructor")).toBe("constructor");
});

it("uses each language's plural forms and digits", async () => {
  expect([1, 2].map(count => plural(count, "{count} title", "{count} titles"))).toEqual(["1 title", "2 titles"]);
  await applyLanguage("fr");
  expect([0, 1, 2].map(count => plural(count, "{count} title", "{count} titles"))).toEqual(["0 titre", "1 titre", "2 titres"]);
  await applyLanguage("de");
  expect(plural(12_000, "{count} title", "{count} titles")).toBe("12.000 Titel");
});

it("puts elements inside a sentence", () => {
  render(<p>{rich("Open {address} or <link>read more</link>.", { address: <b>volt.local</b>, link: text => <a href="/help">{text}</a> })}</p>);
  expect(screen.getByRole("link", { name: "read more" }).closest("p")).toHaveTextContent("Open volt.local or read more.");
});

function Page({ userId = "ana" }: { userId?: string }) {
  useLanguage();
  useSavedLanguage(userId, "token");
  return <><h1>{t("Settings")}</h1><LanguageControl accessToken="token" /></>;
}

it("changes the page at once and saves the choice with the account", async () => {
  const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () => saved(null));
  render(<Page />);
  await userEvent.selectOptions(screen.getByLabelText("Language"), "de");
  expect(await screen.findByRole("heading", { name: "Einstellungen" })).toBeInTheDocument();
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  expect(JSON.parse(String(fetch.mock.calls[1][1]?.body)).variables.input).toMatchObject({
    displayPreferencesId: "volt-language", customPrefs: [{ key: "language", value: "de" }],
  });
});

it("follows the person who signs in, and says when a choice was not saved", async () => {
  const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () => saved("es"));
  const page = render(<Page />);
  expect(await screen.findByRole("heading", { name: "Ajustes" })).toBeInTheDocument();
  fetch.mockImplementation(async () => saved(null));
  browserSpeaks("en-GB");
  page.rerender(<Page userId="ben" />);
  expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
  fetch.mockRejectedValue(new Error("offline"));
  await userEvent.selectOptions(screen.getByLabelText("Language"), "de");
  expect(await screen.findByRole("alert")).toHaveTextContent("konnte aber nicht in deinem Konto gespeichert werden");
});

it("keeps a choice made while the saved one was still loading", async () => {
  let answer: (response: Response) => void = () => undefined;
  vi.spyOn(globalThis, "fetch").mockReturnValue(new Promise(resolve => { answer = resolve; }));
  const loading = loadSavedLanguage("token");
  await act(async () => { await applyLanguage("de"); });
  answer(saved("es"));
  await loading;
  expect(currentLanguage()).toBe("de");
});
