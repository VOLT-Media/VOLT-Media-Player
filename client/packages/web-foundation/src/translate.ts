import { resolveBrowserEndpoint } from "./browser";

/**
 * VOLT's own words in other languages. The English text in the code is the key, so
 * anything without a translation still reads correctly. See translations/README.md.
 */

type Forms = Partial<Record<Intl.LDMLPluralRule, string>>;
export type Catalogue = Record<string, string | Forms>;
export type TextValues = Record<string, string | number | null | undefined>;

/** Named in their own language, so people can find theirs whatever is showing now. */
export const LANGUAGES = [
  { code: "en", name: "English" },
  { code: "de", name: "Deutsch" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "pt-BR", name: "Português (Brasil)" },
] as const;
export type Language = (typeof LANGUAGES)[number]["code"];
/** "" follows the browser. */
export type LanguageChoice = Language | "";

const catalogues: Record<Exclude<Language, "en">, () => Promise<{ default: Catalogue }>> = {
  de: () => import("../translations/de.json"),
  es: () => import("../translations/es.json"),
  fr: () => import("../translations/fr.json"),
  "pt-BR": () => import("../translations/pt-BR.json"),
};

const STORAGE_KEY = "volt.language";
const SAVED_ID = "volt-language";
const SAVED_CLIENT = "volt";
const FIRST_LOAD_LIMIT_MS = 3_000;

let choice: LanguageChoice = "";
let language: Language = "en";
let catalogue: Catalogue = {};
let snapshot = "en/";
let latestChange = 0;
const listeners = new Set<() => void>();

const isChoice = (value: unknown): value is LanguageChoice => value === "" || LANGUAGES.some(({ code }) => code === value);
const primary = (code: string) => code.toLowerCase().split(/[-_]/)[0];

/** The first language this browser asks for that VOLT has, ignoring the region. */
export function matchLanguage(wanted: readonly string[]): Language {
  for (const code of wanted) {
    const match = LANGUAGES.find(item => item.code.toLowerCase() === code.toLowerCase())
      ?? LANGUAGES.find(item => primary(item.code) === primary(code));
    if (match) return match.code;
  }
  return "en";
}

const browserLanguages = () => navigator.languages?.length ? navigator.languages : [navigator.language || "en"];

export const currentLanguage = (): Language => language;
export const languageChoice = (): LanguageChoice => choice;

/**
 * What to give Intl and toLocaleString. The browser's own region is kept where it speaks
 * the shown language, so English in Britain keeps British dates.
 */
export function locale(): string | undefined {
  const regional = browserLanguages().find(code => primary(code) === primary(language));
  return regional ?? (choice ? language : undefined);
}

/** For React's useSyncExternalStore: changes whenever the words on screen should. */
export const languageSnapshot = () => snapshot;
export function subscribeToLanguage(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** Shows a language now. A catalogue that cannot be fetched leaves the current one in place. */
export async function applyLanguage(next: LanguageChoice): Promise<boolean> {
  const change = ++latestChange;
  const wanted = next || matchLanguage(browserLanguages());
  let loaded: Catalogue = {};
  if (wanted !== "en") {
    try { loaded = wanted === language ? catalogue : (await catalogues[wanted]()).default; }
    catch { return false; }
  }
  if (change !== latestChange) return true;
  choice = next;
  language = wanted;
  catalogue = loaded;
  snapshot = `${language}/${choice}`;
  document.documentElement.lang = language;
  try { localStorage.setItem(STORAGE_KEY, choice); } catch { /* Private browsing: this visit only. */ }
  listeners.forEach(listener => listener());
  return true;
}

/** Call before the first render, so the page does not start in English and then change. */
export async function initializeLanguage(): Promise<void> {
  let stored: string | null = null;
  try { stored = localStorage.getItem(STORAGE_KEY); } catch { /* Follow the browser. */ }
  await Promise.race([
    applyLanguage(isChoice(stored) ? stored : ""),
    new Promise(resolve => window.setTimeout(resolve, FIRST_LOAD_LIMIT_MS)),
  ]);
}

async function graphql<T>(token: string, query: string, variables: unknown): Promise<T | null> {
  const response = await fetch(resolveBrowserEndpoint() + "/graphql", {
    method: "POST", credentials: "include",
    headers: { "Content-Type": "application/json", Authorization: "Bearer " + token },
    body: JSON.stringify({ query, variables }),
  });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const body = await response.json() as { data?: T; errors?: { message: string }[] };
  if (body.errors?.length) throw new Error(body.errors[0].message);
  return body.data ?? null;
}

/** Brings in the signed-in person's language, chosen here or on another device. */
export async function loadSavedLanguage(token: string): Promise<void> {
  const startedAt = latestChange;
  const data = await graphql<{ displayPreferences: { customPrefs: { key: string; value: string }[] } | null }>(token,
    `query SavedLanguage($id: String!, $client: String!) {
      displayPreferences(displayPreferencesId: $id, client: $client) { customPrefs { key value } }
    }`, { id: SAVED_ID, client: SAVED_CLIENT });
  const saved = data?.displayPreferences?.customPrefs.find(({ key }) => key === "language")?.value ?? "";
  // A choice made while this was loading is newer than what the server had.
  if (startedAt === latestChange && isChoice(saved) && saved !== choice) await applyLanguage(saved);
}

export async function saveLanguage(token: string, next: LanguageChoice): Promise<void> {
  await graphql(token, `mutation SaveLanguage($input: SaveDisplayPreferencesInputType!) {
    saveDisplayPreferences(input: $input) { displayPreferencesId }
  }`, { input: { displayPreferencesId: SAVED_ID, client: SAVED_CLIENT, customPrefs: [{ key: "language", value: next }] } });
}

/** "Series##one show" is the word "Series" with a note that tells two meanings apart. */
const withoutNote = (text: string) => text.split("##")[0];

export function fillIn(text: string, values: TextValues = {}): string {
  return text.replace(/\{(\w+)\}/g, (placeholder, name: string) => values[name] == null ? placeholder : String(values[name]));
}

/** The shown language's version of a text, with its {placeholders} still in it. */
export function translated(text: string): string {
  const entry = Object.prototype.hasOwnProperty.call(catalogue, text) ? catalogue[text] : undefined;
  return (typeof entry === "string" ? entry : entry?.other) || withoutNote(text);
}

/** t("Remove {name}?", { name }) */
export const t = (text: string, values?: TextValues): string => fillIn(translated(text), values);

/** Marks a text for translation where it is only stored. Show it later with t(). */
export const msg = <T extends string>(text: T): T => text;

/** plural(films, "{count} film", "{count} films") */
export function plural(count: number, one: string, other: string, values?: TextValues): string {
  const all = { count: count.toLocaleString(locale()), ...values };
  const entry = Object.prototype.hasOwnProperty.call(catalogue, other) ? catalogue[other] : undefined;
  if (typeof entry === "string") return fillIn(entry, all);
  const form = entry && (entry[new Intl.PluralRules(language).select(count)] || entry.other);
  return fillIn(form || withoutNote(count === 1 ? one : other), all);
}
