import { t } from "@volt/web-foundation";
import { useEffect, useRef, useState } from "react";
import type { ConnectionSnapshot } from "@volt/web-foundation";

import { ServerLinkDialog, reachabilityLabels, useReachability, useServerLinks } from "./server-links";

export function connectionLabel(connection?: ConnectionSnapshot): string {
  const state = connection?.state ?? "restoring";
  return state === "ready" ? t("Connected") : state === "restoring" ? t("Connecting…") : t("Connection interrupted");
}

/** Shows which server is being managed and jumps to the others that were saved. */
export function ServerSwitcher({ connection, server, manage }: {
  connection?: ConnectionSnapshot; server?: { name: string; version: string } | null;
  /** Saved servers are only readable by administrators. */
  manage: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [adding, setAdding] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const saved = useServerLinks(manage);
  const reachable = useReachability(saved.links.map(link => link.url), open);
  const status = connectionLabel(connection);

  useEffect(() => {
    if (!open) return;
    const closeOutside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", closeOutside);
    return () => document.removeEventListener("pointerdown", closeOutside);
  }, [open]);

  const current = <>
    <i data-online={connection?.state === "ready"} aria-hidden="true" />
    <span><strong>{server?.name || t("VOLT server")}</strong><small>{server?.version && `v${server.version} · `}{status}</small></span>
  </>;
  if (!manage) return <div className="server-switcher"><div className="server-switcher-current" role="status" title={connection?.last_error ?? status}>{current}</div></div>;
  return <div className="server-switcher" ref={root} onKeyDown={event => {
    if (event.key === "Escape" && open && !adding) {
      event.stopPropagation();
      setOpen(false);
      root.current?.querySelector<HTMLElement>(".server-switcher-current")?.focus();
    }
  }}>
    <button type="button" className="server-switcher-current" aria-expanded={open} aria-controls="server-switcher-list" title={connection?.last_error ?? status}
      onClick={() => setOpen(!open)}>{current}<span className="server-switcher-arrow" aria-hidden="true">▾</span></button>
    {open && <div className="server-switcher-list" id="server-switcher-list">
      {saved.links.length ? <ul aria-label={t("Your other servers")}>{saved.links.map(link => {
        const state = reachable[link.url] ?? "checking";
        return <li key={link.url}><a href={`${link.url}/admin/`} rel="noreferrer">
          <i data-online={state === "online"} data-state={state} aria-hidden="true" /><span><strong>{link.name}</strong><small>{t(reachabilityLabels[state])}</small></span></a></li>;
      })}</ul> : <p>{saved.loadError ? t("Your saved servers couldn’t be loaded.") : t("Look after more than one VOLT server? Add the others here to switch between them.")}</p>}
      <button type="button" className="secondary-button" disabled={!saved.loaded} onClick={() => { saved.setError(null); setAdding(true); }}>{t("+ Add server")}</button>
    </div>}
    {adding && <ServerLinkDialog {...saved} onClose={() => setAdding(false)} />}
  </div>;
}
