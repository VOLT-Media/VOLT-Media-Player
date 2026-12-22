import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { BrowseArtwork, BrowseShelf } from "./browse";
import { LiveTvPlayer, type KodiEntry } from "./live-tv";
import { BrowseSkeleton } from "./loading";
import type { VoltRuntimeLike } from "./runtime/module";
import "./addons.css";

export const ADDONS_ROUTE = "/player/add-ons";

type Source = { id: string; name: string };
export type AddonRow = { source: string; id: string; name: string; items: KodiEntry[] };

export function addonRoute(source: string, folder: string, name: string, play = false) {
  const params = new URLSearchParams({ source, [play ? "play" : "folder"]: folder, name });
  return `${ADDONS_ROUTE}?${params}`;
}

/** Group home entries by the add-on that offered them, keeping the server's order. */
export function addonRows(source: string, entries: KodiEntry[]): AddonRow[] {
  const rows = new Map<string, AddonRow>();
  for (const entry of entries) {
    if (!entry.groupId) continue;
    const row = rows.get(entry.groupId) ?? { source, id: entry.groupId, name: entry.group ?? t("Add-on"), items: [] };
    // An add-on that asks a question first only offers its own page.
    if (entry.id !== entry.groupId) row.items.push(entry);
    rows.set(entry.groupId, row);
  }
  return [...rows.values()];
}

const RETRY_DELAYS = [1500, 3000, 6000, 12000, 24000];

/** Add-on menus as home rows, so people can open a section or play without browsing first. */
export function AddonHomeShelves({ runtime }: { runtime: VoltRuntimeLike }) {
  const [rows, setRows] = useState<AddonRow[]>([]);
  useEffect(() => {
    let active = true;
    let timer: number | undefined;
    async function load(attempt: number) {
      try {
        if (!runtime.loadLiveTv || !runtime.kodiMenu) return;
        const sources: Source[] = (await runtime.loadLiveTv(false)).liveTv.kodiSources ?? [];
        if (!sources.length) return;
        const next: AddonRow[] = [];
        for (const source of sources) {
          const { kodiMenu } = await runtime.kodiMenu(source.id, "home");
          next.push(...addonRows(source.id, kodiMenu));
        }
        if (!active) return;
        setRows(next);
        // The server loads add-on menus in the background; ask again until they arrive.
        if ((!next.length || next.some(row => !row.items.length)) && attempt < RETRY_DELAYS.length)
          timer = window.setTimeout(() => void load(attempt + 1), RETRY_DELAYS[attempt]);
      } catch {
        // Add-ons are optional on Home; the rest of the page still works.
      }
    }
    void load(0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [runtime]);
  if (!rows.length) return null;
  return <div className="addon-home-rows">
    {rows.map(row => <BrowseShelf key={`${row.source}:${row.id}`} title={row.name}
      action={<Link className="addon-open-link" to={addonRoute(row.source, row.id, row.name)}>{t("Open {name}", { name: row.name })}</Link>}>
      {row.items.length ? row.items.map(item => <AddonCard key={item.id} source={row.source} entry={item} />)
        : <AddonCard source={row.source} entry={{ id: row.id, name: t("Open {name}", { name: row.name }), folder: true }} />}
    </BrowseShelf>)}
  </div>;
}

function AddonCard({ source, entry, grid = false }: { source: string; entry: KodiEntry; grid?: boolean }) {
  return <Link className={`browse-title addon-card${grid ? " addon-card-grid" : ""}`}
    to={addonRoute(source, entry.id, entry.name, !entry.folder)}
    aria-label={entry.folder ? t("Open {name}", { name: entry.name }) : t("Play {name}", { name: entry.name })}>
    <BrowseArtwork title={entry.name} />
    <span className="addon-kind" aria-hidden="true">{entry.folder ? t("Folder") : t("Play")}</span>
    <div className="browse-caption"><strong>{entry.name}</strong></div>
  </Link>;
}

/** One page for every add-on folder: each step is a history entry, so Back on a remote returns. */
export function AddonRoute({ runtime, onPlaying }: { runtime: VoltRuntimeLike; onPlaying?: () => void }) {
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const source = params.get("source") ?? "";
  const folder = params.get("folder") ?? "root";
  const play = params.get("play");
  const name = params.get("name") ?? "Add-ons";
  const back = () => (window.history.state?.idx ?? 0) > 0 ? navigate(-1) : navigate("/player");
  if (play && source) return <LiveTvPlayer runtime={runtime} onClose={back} onPlaying={onPlaying}
    channel={{ id: `kodi:${source}:${play}`, name, number: "", group: "", sourceName: "", programs: [] }} />;
  return <AddonFolder key={`${source}:${folder}`} runtime={runtime} source={source} folder={folder} name={name} />;
}

function AddonFolder({ runtime, source, folder, name }: { runtime: VoltRuntimeLike; source: string; folder: string; name: string }) {
  const [entries, setEntries] = useState<KodiEntry[] | null>(null);
  const [error, setError] = useState("");
  const [noAddons, setNoAddons] = useState(false);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    let timer: number | undefined;
    async function load(attempt: number) {
      try {
        if (!runtime.kodiMenu) throw Error(t("Update this player to open add-ons."));
        let id = source;
        if (!id) {
          const sources = (await runtime.loadLiveTv?.(false))?.liveTv.kodiSources ?? [];
          if (!sources.length) { if (active) setNoAddons(true); return; }
          id = sources[0].id;
        }
        const { kodiMenu } = await runtime.kodiMenu(id, folder);
        if (active) { setEntries(kodiMenu); setError(""); }
      } catch (e) {
        const message = e instanceof Error ? e.message : t("This add-on page could not open.");
        // The server opens one add-on page at a time; wait briefly and try again.
        if (active && /another plug-in directory/i.test(message) && attempt < 8)
          timer = window.setTimeout(() => void load(attempt + 1), 1200);
        else if (active) setError(message);
      }
    }
    setEntries(null);
    setNoAddons(false);
    void load(0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [runtime, source, folder, retry]);
  return <section className="addon-page" aria-labelledby="addon-heading">
    <h1 id="addon-heading">{name}</h1>
    {noAddons ? <div className="empty-note"><h2>{t("No add-ons yet")}</h2>
      <p>{t("An administrator can add them in Server settings.")}</p></div>
      : error ? <div className="error-card" role="alert">{error}
      <button className="secondary-button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></div>
      : !entries ? <BrowseSkeleton label={t("Opening {name}", { name })} />
      : entries.length === 0 ? <p>{t("This page is empty.")}</p>
      : <div className="catalog-grid addon-grid">{entries.map(entry =>
        <AddonCard key={entry.id} source={source} entry={entry} grid />)}</div>}
  </section>;
}
