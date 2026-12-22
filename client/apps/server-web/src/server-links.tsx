import { msg, t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { useQuery } from "urql";

import { useAdminMutation } from "./admin-mutation";
import { AdminDialog } from "./dialog";
import { useReexecuteOnInvalidation } from "./invalidation";

export type ServerLink = { name: string; url: string };
export type Reachability = "checking" | "online" | "offline" | "unknown";

const SERVER_LINKS_QUERY = `query SavedServers { serverLinks { name url } }`;
const SAVE_SERVER_LINKS = `mutation SaveServerLinks($links: [ServerLinkInput!]!) { saveServerLinks(links: $links) { name url } }`;
const DEFAULT_PORT = 7071;

/**
 * Turns what someone types ("192.168.1.20", "media.example.com") into the
 * address to save. Bare local names and IP addresses get VOLT's usual port.
 */
export function serverAddress(value: string): string | null {
  const typed = value.trim();
  if (!typed) return null;
  const hasScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(typed);
  try {
    const url = new URL(hasScheme ? typed : `http://${typed}`);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (url.username || url.password || !url.hostname) return null;
    if (!hasScheme) {
      const local = url.hostname === "localhost" || url.hostname.startsWith("[") || /^\d+(\.\d+){3}$/.test(url.hostname)
        || !url.hostname.includes(".") || /\.(local|lan|internal|home\.arpa)$/i.test(url.hostname);
      if (local && !url.port) url.port = String(DEFAULT_PORT);
      if (!local) url.protocol = "https:";
    }
    return url.origin;
  } catch {
    return null;
  }
}

/** Asks another server if it is up. The answer's content is not readable from here. */
export async function checkServer(url: string, timeoutMs = 5000): Promise<Reachability> {
  // A secure page may not contact a plain http address, so there is nothing to report.
  if (window.location.protocol === "https:" && url.startsWith("http:")) return "unknown";
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);
  try {
    await fetch(`${url}/health`, { mode: "no-cors", cache: "no-store", credentials: "omit", signal: controller.signal });
    return "online";
  } catch {
    return "offline";
  } finally {
    window.clearTimeout(timer);
  }
}

export function useReachability(urls: string[], enabled: boolean): Record<string, Reachability> {
  const [states, setStates] = useState<Record<string, Reachability>>({});
  const key = urls.join("\n");
  useEffect(() => {
    if (!enabled || !key) return;
    let current = true;
    for (const url of key.split("\n")) {
      setStates(previous => ({ ...previous, [url]: "checking" }));
      void checkServer(url).then(state => { if (current) setStates(previous => ({ ...previous, [url]: state })); });
    }
    return () => { current = false; };
  }, [key, enabled]);
  return states;
}

export const reachabilityLabels: Record<Reachability, string> = {
  checking: msg("Checking…"), online: msg("Online"), offline: msg("Can’t be reached"), unknown: msg("Can’t check from here"),
};

export function useServerLinks(enabled: boolean) {
  const [result, refresh] = useQuery<{ serverLinks: ServerLink[] }>({
    query: SERVER_LINKS_QUERY, pause: !enabled, requestPolicy: "cache-and-network",
  });
  useReexecuteOnInvalidation(["operations"], refresh, !enabled);
  const { run, busy, error, setError } = useAdminMutation();
  const links = result.data?.serverLinks ?? [];
  const save = async (next: ServerLink[]) => {
    const saved = await run(SAVE_SERVER_LINKS, { links: next.map(({ name, url }) => ({ name, url })) }, ["operations", "audit"]);
    return saved !== null;
  };
  return { links, loaded: Boolean(result.data), loadError: result.error, save, busy, error, setError };
}

/** Add another VOLT server to the list, or change one that is already there. */
export function ServerLinkDialog({ links, editing, save, busy, error, onClose }: {
  links: ServerLink[]; editing?: ServerLink; save: (links: ServerLink[]) => Promise<boolean>;
  busy: boolean; error: string | null; onClose: () => void;
}) {
  const [address, setAddress] = useState(editing?.url ?? "");
  const [name, setName] = useState(editing?.name ?? "");
  const [problem, setProblem] = useState<string | null>(null);
  const [state, setState] = useState<Reachability | null>(null);
  const url = serverAddress(address);
  return <AdminDialog title={editing ? t("Edit server") : t("Add a server")} busy={busy} onClose={onClose}
    description={t("Save another VOLT server you look after, so you can jump between them from the menu. You sign in to each one with its own account.")}>
    <form className="stack" onSubmit={async event => {
      event.preventDefault();
      if (busy) return;
      if (!url) { setProblem(t("Enter an address such as 192.168.1.20 or media.example.com.")); return; }
      if (url !== editing?.url && (url === window.location.origin || links.some(link => link.url === url))) {
        setProblem(url === window.location.origin ? t("That’s the server you’re using now.") : t("That server is already in your list."));
        return;
      }
      const link = { url, name: name.trim() || new URL(url).hostname };
      if (await save(editing ? links.map(item => item.url === editing.url ? link : item) : [...links, link])) onClose();
    }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>{t("Server address")}<input data-autofocus required value={address} placeholder="192.168.1.20" autoCapitalize="none" spellCheck={false} inputMode="url"
          onChange={event => { setAddress(event.target.value); setProblem(null); setState(null); }}
          onBlur={() => { if (url) { setState("checking"); void checkServer(url).then(setState); } }} /></label>
        <p className="field-help" role="status">{url && state ? `${url}: ${state === "offline" ? t("Can’t be reached. You can still save it.") : t(reachabilityLabels[state])}` : t("The port is {port} unless you type another.", { port: DEFAULT_PORT })}</p>
        <label>{t("Name (optional)")}<input value={name} maxLength={64} placeholder={t("Holiday home")} onChange={event => setName(event.target.value)} /></label>
      </fieldset>
      {(problem || error) && <div className="error-card" role="alert">{problem ?? error}</div>}
      <div className="dialog-actions"><button type="button" className="secondary-button" disabled={busy} onClick={onClose}>{t("Cancel")}</button>
        <button type="submit" className="primary-button" disabled={busy}>{busy ? t("Saving…") : editing ? t("Save changes") : t("Add server")}</button></div>
    </form>
  </AdminDialog>;
}
