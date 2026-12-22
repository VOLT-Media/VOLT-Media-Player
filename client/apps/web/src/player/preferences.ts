import { useEffect, useSyncExternalStore } from "react";
import { resolveBrowserEndpoint } from "@volt/web-foundation";
import type { TrackPreferences, VoltRuntimeLike } from "../runtime/module";

/**
 * How one person likes to watch: the look of subtitles, their languages, and the
 * timing fixes they made for particular files. Kept on the server so every device
 * agrees, with a local copy so playback never waits for it.
 */
export type PlayerPreferences = {
  subtitleSize: "small" | "medium" | "large" | "huge";
  subtitleColor: "white" | "yellow" | "cyan";
  subtitleBackground: "outline" | "shade" | "solid";
  subtitlePosition: "bottom" | "raised" | "top";
  subtitleMode: "off" | "always" | "foreign";
  subtitleLanguage: string | null;
  audioLanguage: string | null;
  skipIntros: "ask" | "always";
  /** Milliseconds to delay a subtitle track, by file and track. Oldest first. */
  subtitleOffsets: Record<string, number>;
};

export const DEFAULT_PREFERENCES: PlayerPreferences = {
  subtitleSize: "medium",
  subtitleColor: "white",
  subtitleBackground: "outline",
  subtitlePosition: "bottom",
  subtitleMode: "off",
  subtitleLanguage: null,
  audioLanguage: null,
  skipIntros: "ask",
  subtitleOffsets: {},
};

const CHOICES = {
  subtitleSize: ["small", "medium", "large", "huge"],
  subtitleColor: ["white", "yellow", "cyan"],
  subtitleBackground: ["outline", "shade", "solid"],
  subtitlePosition: ["bottom", "raised", "top"],
  subtitleMode: ["off", "always", "foreign"],
  skipIntros: ["ask", "always"],
} as const;

export const MAX_SUBTITLE_OFFSET_MS = 60_000;
const MAX_SAVED_OFFSETS = 100;
const SAVE_DELAY_MS = 800;
const PREFERENCES_ID = "volt-player";
const PREFERENCES_CLIENT = "volt";

const LOAD_QUERY = `query PlayerPreferences($id: String!, $client: String!) {
  displayPreferences(displayPreferencesId: $id, client: $client) { customPrefs { key value } }
}`;
const SAVE_MUTATION = `mutation SavePlayerPreferences($input: SaveDisplayPreferencesInputType!) {
  saveDisplayPreferences(input: $input) { displayPreferencesId }
}`;

function parseOffsets(value: unknown): Record<string, number> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(Object.entries(value)
    .filter((entry): entry is [string, number] => typeof entry[1] === "number" && Number.isFinite(entry[1]) && entry[1] !== 0)
    .slice(-MAX_SAVED_OFFSETS));
}

/** Accepts anything an older or newer version stored; unknown values keep the default. */
export function parsePreferences(entries: Record<string, unknown>): PlayerPreferences {
  const result: Record<string, unknown> = { ...DEFAULT_PREFERENCES };
  for (const [key, allowed] of Object.entries(CHOICES)) {
    if ((allowed as readonly unknown[]).includes(entries[key])) result[key] = entries[key];
  }
  for (const key of ["subtitleLanguage", "audioLanguage"]) {
    const value = entries[key];
    if (typeof value === "string" && /^[a-z]{2,3}([-_][\w-]+)?$/i.test(value)) result[key] = value;
  }
  let offsets = entries.subtitleOffsets;
  if (typeof offsets === "string") {
    try { offsets = JSON.parse(offsets); } catch { offsets = null; }
  }
  result.subtitleOffsets = parseOffsets(offsets);
  return result as PlayerPreferences;
}

function serialize(preferences: Partial<PlayerPreferences>) {
  return Object.entries(preferences).map(([key, value]) => ({
    key, value: value === null ? "" : typeof value === "string" ? value : JSON.stringify(value),
  }));
}

/** Direct requests: the runtime runs its commands one at a time, and playback must not queue behind these. */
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

class PreferencesStore {
  private value: PlayerPreferences;
  private readonly listeners = new Set<() => void>();
  private unsaved: Partial<PlayerPreferences> = {};
  private timer: number | undefined;
  private loaded: Promise<void> | null = null;

  constructor(private readonly profileId: string) {
    let stored: Record<string, unknown> = {};
    try { stored = JSON.parse(localStorage.getItem(this.storageKey) ?? "{}") ?? {}; } catch { /* Start from the defaults. */ }
    this.value = parsePreferences(stored);
  }

  private get storageKey() { return "volt.playerPreferences/" + this.profileId; }

  snapshot = () => this.value;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  private set(value: PlayerPreferences) {
    this.value = value;
    try { localStorage.setItem(this.storageKey, JSON.stringify(value)); } catch { /* Private browsing: this visit only. */ }
    this.listeners.forEach(listener => listener());
  }

  /** Brings in choices made on other devices, once per visit. */
  load(token: string): Promise<void> {
    this.loaded ??= graphql<{ displayPreferences: { customPrefs: { key: string; value: string }[] } | null }>(
      token, LOAD_QUERY, { id: PREFERENCES_ID, client: PREFERENCES_CLIENT },
    ).then(data => {
      const saved = data?.displayPreferences?.customPrefs;
      if (saved?.length) {
        this.set({ ...parsePreferences(Object.fromEntries(saved.map(({ key, value }) => [key, value]))), ...this.unsaved });
      }
    }).catch(() => { this.loaded = null; });
    return this.loaded;
  }

  update(change: Partial<PlayerPreferences>, token: () => string | null | undefined) {
    this.unsaved = { ...this.unsaved, ...change };
    this.set({ ...this.value, ...change });
    window.clearTimeout(this.timer);
    this.timer = window.setTimeout(() => this.save(token), SAVE_DELAY_MS);
  }

  private save(token: () => string | null | undefined) {
    const accessToken = token();
    if (!accessToken) return;
    const change = this.unsaved;
    this.unsaved = {};
    void graphql(accessToken, SAVE_MUTATION, {
      input: { displayPreferencesId: PREFERENCES_ID, client: PREFERENCES_CLIENT, customPrefs: serialize(change) },
    // Kept locally and sent along with the next change.
    }).catch(() => { this.unsaved = { ...change, ...this.unsaved }; });
  }
}

const stores = new Map<string, PreferencesStore>();

function storeFor(runtime: VoltRuntimeLike): PreferencesStore {
  const profileId = runtime.authSnapshot().viewer?.profile.id ?? "signed-out";
  let store = stores.get(profileId);
  if (!store) stores.set(profileId, store = new PreferencesStore(profileId));
  return store;
}

export function resetPlayerPreferences() { stores.clear(); }

/** Fetches the signed-in person's choices ahead of time, so the first title can use them. */
export function usePlayerPreferencesSync(runtime: VoltRuntimeLike | null, accessToken: string | null | undefined) {
  useEffect(() => {
    if (runtime && accessToken) void storeFor(runtime).load(accessToken);
  }, [runtime, Boolean(accessToken)]);
}

export function usePlayerPreferences(runtime: VoltRuntimeLike) {
  const store = storeFor(runtime);
  const preferences = useSyncExternalStore(store.subscribe, store.snapshot);
  const update = (change: Partial<PlayerPreferences>) => store.update(change, () => runtime.authSnapshot().access_token);
  return [preferences, update] as const;
}

/** What to ask the runtime for, or null when the file's own defaults are fine. */
export function trackPreferences(runtime: VoltRuntimeLike): TrackPreferences | null {
  const { audioLanguage, subtitleLanguage, subtitleMode } = storeFor(runtime).snapshot();
  return audioLanguage || subtitleMode !== "off" ? { audioLanguage, subtitleLanguage, subtitleMode } : null;
}

export const subtitleOffsetKey = (mediaSourceId: string, streamIndex: number) => `${mediaSourceId}:${streamIndex}`;

/** Re-adds the key at the end, so the oldest timing fixes are dropped first. */
export function withSubtitleOffset(offsets: Record<string, number>, key: string, offsetMs: number): Record<string, number> {
  const { [key]: _replaced, ...others } = offsets;
  const limited = Math.max(-MAX_SUBTITLE_OFFSET_MS, Math.min(MAX_SUBTITLE_OFFSET_MS, Math.round(offsetMs)));
  return parseOffsets(limited === 0 ? others : { ...others, [key]: limited });
}
