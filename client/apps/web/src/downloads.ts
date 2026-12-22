/**
 * Titles kept on a phone or tablet. The VOLT phone apps do the downloading and have their
 * own screen and player for it, which work when the server can't be reached. The page
 * starts downloads, shows how far they are, and carries viewing progress back and forth.
 */
import { useEffect, useRef, useSyncExternalStore } from "react";
import { resolveBrowserEndpoint, t } from "@volt/web-foundation";
import { nativePlaybackProfile } from "./native-video";
import type { VoltRuntimeLike } from "./runtime/module";

/** Each argument is JSON. Answers come through `window.__voltDownloads`. */
type DownloadsBridge = {
  /** Whose downloads to show: `{id, name}`, or `null` once nobody is signed in. */
  setAccount(account: string): void;
  /** Adds titles, or gives a title that is already there a new link. */
  start(request: string): void;
  remove(itemRefs: string): void;
  /** What the server now knows about each title. */
  synced(progress: string): void;
  refresh(): void;
  /** Opens the app's own Downloads screen. */
  open(): void;
};

export type DownloadState = "queued" | "preparing" | "downloading" | "paused" | "done" | "failed"
  /** The server no longer knows the link. A new one continues the download. */
  | "expired"
  /** Deleted from the device, but the server hasn't heard yet how far it was watched. */
  | "removed";
export type DownloadQuality = "ORIGINAL" | "HIGH" | "MEDIUM" | "LOW";

export type DownloadedItem = {
  itemRef: string;
  state: DownloadState;
  percent: number | null;
  quality: DownloadQuality;
  message?: string | null;
  positionMs: number;
  durationMs: number | null;
  /** When it was last played in the app, until the server has been told. */
  watchedAtMs: number | null;
};
export type DownloadsState = { items: DownloadedItem[]; freeBytes?: number | null };

declare global {
  interface Window {
    VoltDownloads?: DownloadsBridge;
    __voltDownloads?: (state: DownloadsState) => void;
  }
}

export function downloadsBridge(): DownloadsBridge | null {
  return typeof window !== "undefined" && window.VoltDownloads ? window.VoltDownloads : null;
}

/** The server takes at most this many titles in one request. */
const REQUEST_LIMIT = 200;
const SYNC_DELAY_MS = 1_000;
const SYNC_INTERVAL_MS = 60_000;
const RENEW_INTERVAL_MS = 10 * 60_000;
const POSTER_WIDTH = 300;
const QUALITY_KEY = "volt.downloadQuality";

let state: DownloadsState = { items: [] };
/** What people see: everything that wasn't deleted. */
let shown: DownloadsState = state;
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

function receive(next: DownloadsState) {
  state = { ...next, items: next.items ?? [] };
  shown = { ...state, items: state.items.filter(item => item.state !== "removed") };
  listeners.forEach(listener => listener());
}

export function useDownloads(): DownloadsState {
  return useSyncExternalStore(subscribe, () => shown);
}

async function graphql<T>(token: string, query: string, variables: unknown): Promise<T> {
  const response = await fetch(resolveBrowserEndpoint() + "/graphql", {
    method: "POST", credentials: "include",
    headers: { "Content-Type": "application/json", Authorization: "Bearer " + token },
    body: JSON.stringify({ query, variables }),
  });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const body = await response.json() as { data?: T; errors?: { message: string }[] };
  if (body.errors?.length) throw new Error(body.errors[0].message);
  if (!body.data) throw new Error(t("The server sent no answer."));
  return body.data;
}

function groups<T>(items: T[]): T[][] {
  const result: T[][] = [];
  for (let index = 0; index < items.length; index += REQUEST_LIMIT) result.push(items.slice(index, index + REQUEST_LIMIT));
  return result;
}

const OPTIONS_QUERY = `query($itemRefs: [String!]!, $profile: PlaybackProfileInputType!) {
  downloadOptions(itemRefs: $itemRefs, profile: $profile) { options { quality estimatedBytes needsPreparing } available message }
}`;
const START_MUTATION = `mutation($itemRefs: [String!]!, $quality: DownloadQuality!, $profile: PlaybackProfileInputType!) {
  startDownloads(itemRefs: $itemRefs, quality: $quality, profile: $profile) {
    downloads { id url itemRef title seriesRef seriesTitle seasonNumber episodeNumber durationMs container estimatedBytes needsPreparing positionMs played }
    message
  }
}`;
const SYNC_MUTATION = `mutation($deviceNowMs: Long!, $entries: [OfflineProgressInput!]!) {
  syncDownloads(deviceNowMs: $deviceNowMs, entries: $entries) { itemRef positionMs played updatedAtMs allowed }
}`;

export type DownloadOption = { quality: DownloadQuality; estimatedBytes: number; needsPreparing: boolean };
export type DownloadOptions = { options: DownloadOption[]; available: number; message: string | null };

function session(runtime: VoltRuntimeLike) {
  const token = runtime.authSnapshot().access_token;
  if (!token) throw new Error(t("Sign in to download videos."));
  return token;
}

export async function loadDownloadOptions(runtime: VoltRuntimeLike, itemRefs: string[]): Promise<DownloadOptions> {
  const profile = nativePlaybackProfile();
  const total: DownloadOptions = { options: [], available: 0, message: null };
  for (const group of groups(itemRefs)) {
    const { downloadOptions } = await graphql<{ downloadOptions: DownloadOptions }>(session(runtime), OPTIONS_QUERY, { itemRefs: group, profile });
    total.available += downloadOptions.available;
    total.message ??= downloadOptions.message;
    for (const option of downloadOptions.options) {
      const known = total.options.find(entry => entry.quality === option.quality);
      if (!known) total.options.push({ ...option });
      else { known.estimatedBytes += option.estimatedBytes; known.needsPreparing ||= option.needsPreparing; }
    }
  }
  return total;
}

/** Artwork the app can show without the server, small enough to keep with every title. */
async function posterData(url: string | null | undefined, token: string): Promise<string | null> {
  if (!url) return null;
  try {
    // The server's own artwork needs the sign-in, and nobody else may get to see that.
    const response = await fetch(url.replace(/^https:\/\/image\.tmdb\.org\/t\/p\/original\//, "https://image.tmdb.org/t/p/w500/"),
      url.startsWith("/artwork/local/") ? { headers: { Authorization: "Bearer " + token }, redirect: "error" } : { credentials: "omit" });
    if (!response.ok) return null;
    const picture = await createImageBitmap(await response.blob());
    const canvas = document.createElement("canvas");
    const scale = Math.min(1, POSTER_WIDTH / picture.width);
    canvas.width = Math.round(picture.width * scale);
    canvas.height = Math.round(picture.height * scale);
    canvas.getContext("2d")?.drawImage(picture, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/jpeg", 0.82);
  } catch { return null; }
}

/** Returns why some titles were left out, if any were. */
export async function startDownloads(runtime: VoltRuntimeLike, itemRefs: string[], quality: DownloadQuality, posterUrl?: string | null): Promise<string | null> {
  const bridge = downloadsBridge();
  const account = runtime.authSnapshot().viewer?.profile.id;
  if (!bridge || !account) return null;
  const profile = nativePlaybackProfile();
  const poster = await posterData(posterUrl, session(runtime));
  let message: string | null = null;
  for (const group of groups(itemRefs)) {
    const { startDownloads: started } = await graphql<{ startDownloads: { downloads: unknown[]; message: string | null } }>(
      session(runtime), START_MUTATION, { itemRefs: group, quality, profile });
    message ??= started.message;
    bridge.start(JSON.stringify({ account, quality, poster, items: started.downloads }));
  }
  return message;
}

export function removeDownloads(itemRefs: string[]) {
  downloadsBridge()?.remove(JSON.stringify(itemRefs));
}

export function rememberedQuality(): DownloadQuality {
  try { return (localStorage.getItem(QUALITY_KEY) as DownloadQuality | null) ?? "ORIGINAL"; } catch { return "ORIGINAL"; }
}

export function rememberQuality(quality: DownloadQuality) {
  try { localStorage.setItem(QUALITY_KEY, quality); } catch { /* Private browsing: ask again next time. */ }
}

export type DownloadSummary = {
  state: "none" | "active" | "failed" | "done";
  /** Of everything asked for, `null` before the first byte. */
  percent: number | null;
  /** Titles that are not on the device or on their way. */
  missing: string[];
  message: string | null;
};

/** One status for a title or for all the episodes of a season. */
export function summarize(items: DownloadedItem[], itemRefs: string[]): DownloadSummary {
  const known = itemRefs.map(ref => items.find(item => item.itemRef === ref));
  const present = known.filter(item => item !== undefined);
  const missing = itemRefs.filter((_, index) => !known[index]);
  const failed = present.find(item => item.state === "failed");
  const active = present.filter(item => item.state !== "done" && item.state !== "failed");
  const progress = present.map(item => item.state === "done" ? 100 : item.percent ?? 0);
  const percent = progress.length ? Math.floor(progress.reduce((sum, value) => sum + value, 0) / progress.length) : 0;
  return {
    state: active.length ? "active" : failed ? "failed" : present.length && !missing.length ? "done" : "none",
    percent: active.length && percent > 0 ? percent : null,
    missing,
    message: failed?.message ?? null,
  };
}

type SyncedProgress = { itemRef: string; positionMs: number; played: boolean; updatedAtMs: number; allowed: boolean };

async function syncProgress(runtime: VoltRuntimeLike) {
  const bridge = downloadsBridge();
  const items = state.items.filter(item => item.state === "done" || item.state === "removed");
  if (!bridge || !items.length) return;
  for (const group of groups(items)) {
    const { syncDownloads } = await graphql<{ syncDownloads: SyncedProgress[] }>(session(runtime), SYNC_MUTATION, {
      deviceNowMs: Date.now(),
      entries: group.map(({ itemRef, positionMs, durationMs, watchedAtMs }) => watchedAtMs === null
        ? { itemRef } : { itemRef, positionMs: Math.round(positionMs), durationMs: durationMs && Math.round(durationMs), watchedAtMs }),
    });
    // The app keeps anything watched while this was on its way: it compares the time it was sent.
    bridge.synced(JSON.stringify(syncDownloads.map(progress => ({
      ...progress, sentWatchedAtMs: group.find(item => item.itemRef === progress.itemRef)?.watchedAtMs ?? null,
    }))));
  }
}

/** Keeps the app's downloads tied to the signed-in person and in step with the server. */
export function useDownloadsSync(runtime: VoltRuntimeLike | null, account: { id: string; name: string } | null, signedOut: boolean, accessToken: string | null) {
  const available = downloadsBridge() !== null;
  const id = account?.id ?? null;
  const name = account?.name ?? "";
  useEffect(() => {
    const bridge = downloadsBridge();
    if (!bridge) return;
    window.__voltDownloads = receive;
    bridge.refresh();
    return () => { delete window.__voltDownloads; };
  }, [available]);
  useEffect(() => {
    // Only a certain answer hides someone's downloads: the server may simply be away.
    if (id) downloadsBridge()?.setAccount(JSON.stringify({ id, name }));
    else if (signedOut) { downloadsBridge()?.setAccount("null"); receive({ items: [] }); }
  }, [available, id, name, signedOut]);

  const renewed = useRef(new Map<string, number>());
  const signedIn = Boolean(accessToken) && id !== null;
  useEffect(() => {
    if (!available || !runtime || !signedIn) return;
    let timer: number | undefined;
    let busy = false;
    let syncedAt = 0;
    let offered = "";
    const unsent = () => state.items.filter(item => item.watchedAtMs !== null).map(item => `${item.itemRef}@${item.watchedAtMs}`).join();
    const run = async () => {
      if (busy) return;
      busy = true;
      offered = unsent();
      try { await syncProgress(runtime); syncedAt = Date.now(); } catch { /* The next visit or reconnection tries again. */ }
      const expired = state.items.filter(item => item.state === "expired" &&
        Date.now() - (renewed.current.get(item.itemRef) ?? -RENEW_INTERVAL_MS) >= RENEW_INTERVAL_MS);
      for (const quality of new Set(expired.map(item => item.quality))) {
        const itemRefs = expired.filter(item => item.quality === quality).map(item => item.itemRef);
        itemRefs.forEach(ref => renewed.current.set(ref, Date.now()));
        try { await startDownloads(runtime, itemRefs, quality); } catch { /* Shown as waiting until it works. */ }
      }
      busy = false;
    };
    const schedule = () => { window.clearTimeout(timer); timer = window.setTimeout(() => void run(), SYNC_DELAY_MS); };
    const changed = () => {
      const pending = unsent();
      const needsLink = state.items.some(item => item.state === "expired" && !renewed.current.has(item.itemRef));
      if ((pending && pending !== offered) || needsLink || (!syncedAt && state.items.length)) schedule();
    };
    const returned = () => {
      if (document.visibilityState !== "visible") return;
      downloadsBridge()?.refresh();
      if (Date.now() - syncedAt >= SYNC_INTERVAL_MS || unsent()) schedule();
    };
    const unsubscribe = subscribe(changed);
    window.addEventListener("online", returned);
    document.addEventListener("visibilitychange", returned);
    changed();
    return () => {
      unsubscribe();
      window.clearTimeout(timer);
      window.removeEventListener("online", returned);
      document.removeEventListener("visibilitychange", returned);
    };
  }, [available, runtime, signedIn, id]);
}

/** For tests. */
export function resetDownloads() { receive({ items: [] }); }
