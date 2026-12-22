import { currentLanguage, msg, t, type AuthSnapshot } from "@volt/web-foundation";
import { PluginPage, pluginPageRoute, rich } from "@volt/web-ui";
import { useRef, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { useQuery } from "urql";

import { useAdminMutation } from "../admin-mutation";
import { AdminDialog, ConfirmDialog } from "../dialog";
import { PLUGINS_CHANGED, usePluginRequest } from "../plugins";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, StatusChip } from "../ui";
import { OwnerOnly } from "./owner-only";
import "./connections.css";

export const ADMIN_PLUGINS_ROUTE = "/admin/plugins";
export const ADMIN_PLUGIN_ROUTE = "/admin/plugins/:plugin/:page";

/** One text, or the same text by language. */
type PluginText = string | Record<string, string>;
type Permission = "titles" | "library" | "people" | "notifications" | "internet" | "home_network";
export type PluginManifest = {
  id: string; name: PluginText; version: string; description?: PluginText; author?: string; website?: string;
  permissions: Permission[]; pages: Array<{ id: string; where: "player" | "admin"; title: PluginText }>;
};
export type InstalledPlugin = { manifest: PluginManifest; enabled: boolean; problem: string | null; installedAtMs: number; updatedAtMs: number };
type OfferedPlugin = { manifest: PluginManifest; installedVersion: string | null };

const LIST = "query InstalledPlugins { installedPlugins }";
const SWITCH = "mutation SetPluginEnabled($id: String!, $enabled: Boolean!) { setPluginEnabled(id: $id, enabled: $enabled) }";
const REMOVE = "mutation RemovePlugin($id: String!) { removePlugin(id: $id) }";

const PERMISSIONS: Record<Permission, string> = {
  titles: msg("Look up movies and shows in VOLT’s title source"),
  library: msg("See which movies and shows are in your libraries"),
  people: msg("See the names of the people on this server"),
  notifications: msg("Send notifications to the people on this server"),
  internet: msg("Contact services on the internet"),
  home_network: msg("Contact other devices on your home network"),
};

function inLanguage(text: PluginText | undefined): string {
  if (!text || typeof text === "string") return text ?? "";
  return text[currentLanguage()] ?? text.en ?? Object.values(text)[0] ?? "";
}

async function sendZip<T>(step: "inspect" | "install", zip: File, accessToken: string | null | undefined): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api/volt/plugins/${step}`, {
      method: "POST", credentials: "include", body: zip,
      headers: { "Content-Type": "application/octet-stream", ...(accessToken ? { Authorization: `Bearer ${accessToken}` } : {}) },
    });
  } catch { throw new Error(t("The server can't be reached. Check the connection and try again.")); }
  const answer = await response.json().catch(() => null) as (T & { message?: string }) | null;
  if (response.ok && answer) return answer;
  if (response.status === 413) throw new Error(t("This file is too large to be a VOLT plugin."));
  throw new Error(answer?.message || t("The server did not answer. Try again."));
}

export function PluginsPage({ auth }: { auth: AuthSnapshot }) {
  return <PageSection title={t("Plugins")} description={t("Add something VOLT doesn’t do by itself. You install a plugin from a zip, and it appears in the player, in this menu, or both.")}>
    <OwnerOnly reason={t("A plugin can contact other services and see what is on this server, so other administrators can’t install one.")}><Plugins accessToken={auth.access_token} /></OwnerOnly>
  </PageSection>;
}

function Plugins({ accessToken }: { accessToken: string | null | undefined }) {
  const [result, reload] = useQuery<{ installedPlugins: InstalledPlugin[] }>({ query: LIST, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const change = useAdminMutation();
  const chooser = useRef<HTMLInputElement>(null);
  const [offer, setOffer] = useState<{ plugin: OfferedPlugin; zip: File } | null>(null);
  const [removing, setRemoving] = useState<InstalledPlugin | null>(null);
  const [sending, setSending] = useState<"inspect" | "install" | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  function changed(said: string) {
    setNotice(said);
    reload({ requestPolicy: "network-only" });
    window.dispatchEvent(new Event(PLUGINS_CHANGED));
  }
  function start() { setError(""); setNotice(""); change.setError(null); }

  async function look(zip: File) {
    start();
    setSending("inspect");
    try { setOffer({ plugin: await sendZip<OfferedPlugin>("inspect", zip, accessToken), zip }); }
    catch (reason) { setError((reason as Error).message); }
    setSending(null);
  }
  async function install({ plugin, zip }: { plugin: OfferedPlugin; zip: File }) {
    start();
    setSending("install");
    try {
      await sendZip("install", zip, accessToken);
      const values = { plugin: inLanguage(plugin.manifest.name), version: plugin.manifest.version };
      setOffer(null);
      changed(plugin.installedVersion ? t("{plugin} is now at version {version}.", values) : t("{plugin} is installed.", values));
    } catch (reason) { setError((reason as Error).message); }
    setSending(null);
  }

  const plugins = result.data?.installedPlugins;
  if (!plugins) {
    return result.error ? <EmptyCatalogState title={t("Plugins couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} /> : <AdminSkeleton label={t("Loading plugins…")} />;
  }

  return <div className="connections">
    {plugins.length === 0 && <EmptyCatalogState title={t("No plugins yet")} body={t("Download a plugin made for VOLT, then choose its zip here. You see what it can do before it is installed.")} />}
    <div>
      <input ref={chooser} type="file" accept=".zip,application/zip" hidden aria-label={t("Plugin zip")}
        onChange={event => { const zip = event.currentTarget.files?.[0]; event.currentTarget.value = ""; if (zip) void look(zip); }} />
      <button type="button" className="primary-button" disabled={!!sending} onClick={() => chooser.current?.click()}>{sending === "inspect" ? t("Checking the file…") : t("Install from a zip")}</button>
    </div>
    {((error && !offer) || (change.error && !removing)) && <div className="error-card" role="alert">{error || change.error}</div>}
    {notice && <div className="notice-card" role="status">{notice}</div>}
    {plugins.length > 0 && <ul className="connection-list" aria-label={t("Plugins")}>{plugins.map(plugin => {
      const { manifest } = plugin;
      const name = inLanguage(manifest.name);
      return <li key={manifest.id} aria-label={name}>
        <div className="connection-heading"><h2>{name}</h2>{!plugin.enabled ? <StatusChip>{t("Off")}</StatusChip>
          : plugin.problem ? <StatusChip tone="bad">{t("Not working")}</StatusChip> : <StatusChip tone="good">{t("On")}</StatusChip>}</div>
        <About manifest={manifest} />
        {plugin.enabled && plugin.problem && <p className="error-card">{plugin.problem}</p>}
        <details><summary>{t("What it can do")}</summary><Permissions wanted={manifest.permissions} /></details>
        <div className="connection-actions">
          {plugin.enabled && manifest.pages.map(page => {
            const to = pluginPageRoute(page.where, manifest.id, page.id);
            return page.where === "admin" ? <Link key={page.id} className="secondary-button" to={to}>{t("Open its settings")}</Link>
              : <a key={page.id} className="secondary-button" href={to}>{t("Open in the player")}</a>;
          })}
          <button type="button" className="secondary-button" disabled={change.busy} onClick={async () => {
            start();
            if (await change.run(SWITCH, { id: manifest.id, enabled: !plugin.enabled }, ["audit"])) changed(plugin.enabled ? t("{plugin} is off. It keeps its data.", { plugin: name }) : t("{plugin} is on.", { plugin: name }));
          }}>{plugin.enabled ? t("Turn off") : t("Turn on")}</button>
          <button type="button" className="secondary-button secondary-button--danger" onClick={() => { start(); setRemoving(plugin); }}>{t("Remove")}</button>
        </div>
      </li>;
    })}</ul>}
    <p className="muted-copy">{rich("Kodi add-ons are something else: they bring channels and videos, and have <link>their own page</link>.", { link: text => <Link to="/admin/kodi">{text}</Link> })}</p>

    {offer && <OfferDialog offer={offer.plugin} before={plugins.find(plugin => plugin.manifest.id === offer.plugin.manifest.id)?.manifest} busy={sending === "install"} error={error}
      onClose={() => { setOffer(null); setError(""); }} onInstall={() => void install(offer)} />}
    {removing && <ConfirmDialog title={t("Remove {plugin}?", { plugin: inLanguage(removing.manifest.name) })} confirmLabel={t("Remove")} busyLabel={t("Removing…")}
      body={<p>{t("Everything it remembers on this server is deleted too. To keep that, turn the plugin off instead.")}</p>}
      busy={change.busy} error={change.error} onClose={() => setRemoving(null)}
      onConfirm={async () => {
        const name = inLanguage(removing.manifest.name);
        if (await change.run(REMOVE, { id: removing.manifest.id }, ["audit"])) { setRemoving(null); changed(t("{plugin} was removed.", { plugin: name })); }
      }} />}
  </div>;
}

function About({ manifest }: { manifest: PluginManifest }) {
  const values = { version: manifest.version, author: manifest.author ?? "" };
  return <>
    <p className="muted-copy">{manifest.author ? t("Version {version}, by {author}", values) : t("Version {version}", values)}
      {manifest.website?.startsWith("https://") && <> · <a href={manifest.website} target="_blank" rel="noreferrer">{t("Website")}</a></>}</p>
    {inLanguage(manifest.description) && <p>{inLanguage(manifest.description)}</p>}
  </>;
}

function Permissions({ wanted, before }: { wanted: Permission[]; before?: Permission[] }) {
  if (!wanted.length) return <p className="muted-copy">{t("Nothing outside its own pages.")}</p>;
  return <ul className="plugin-permissions">{wanted.map(permission => <li key={permission}>{t(PERMISSIONS[permission])}
    {before && !before.includes(permission) && <> <StatusChip tone="warn">{t("New##permission")}</StatusChip></>}</li>)}</ul>;
}

function OfferDialog({ offer, before, busy, error, onInstall, onClose }: {
  offer: OfferedPlugin; before?: PluginManifest; busy: boolean; error: string; onInstall: () => void; onClose: () => void;
}) {
  const values = { plugin: inLanguage(offer.manifest.name), version: offer.manifest.version, before: offer.installedVersion };
  const again = offer.installedVersion === offer.manifest.version;
  return <AdminDialog title={!offer.installedVersion ? t("Install {plugin}?", values) : again ? t("Install {plugin} again?", values) : t("Update {plugin}?", values)} busy={busy} onClose={onClose}>
    <div className="dialog-body">
      {offer.installedVersion && <p>{again ? t("This version is installed already.") : t("Version {before} becomes version {version}.", values)} {t("Its data stays.")}</p>}
      <About manifest={offer.manifest} />
      <strong>{t("It will be able to:")}</strong>
      <Permissions wanted={offer.manifest.permissions} before={before?.permissions} />
      <p className="muted-copy">{t("VOLT hasn’t checked this plugin. Only install it if you trust where you got it.")}</p>
    </div>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="dialog-actions">
      <button type="button" className="secondary-button" data-autofocus disabled={busy} onClick={onClose}>{t("Cancel")}</button>
      <button type="button" className="primary-button" disabled={busy} onClick={onInstall}>{busy ? t("Installing…") : offer.installedVersion && !again ? t("Update") : t("Install")}</button>
    </div>
  </AdminDialog>;
}

function Poster({ url }: { url: string | undefined }) {
  const [failed, setFailed] = useState(false);
  return url && !failed ? <img src={url} alt="" loading="lazy" onError={() => setFailed(true)} /> : null;
}

/** A page that a plugin adds to server admin. */
export function AdminPluginPage() {
  const { plugin = "", page = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const request = usePluginRequest();
  return <PluginPage key={`${plugin}/${page}`} plugin={plugin} page={page} request={request}
    search={params.get("q") ?? ""} onSearch={text => setParams(text ? { q: text } : {}, { replace: true })}
    poster={url => <Poster key={url} url={url} />}
    dialog={({ title, busy, onClose, children }) => <AdminDialog title={title} busy={busy} onClose={onClose}>{children}</AdminDialog>}
    link={({ to, ...rest }) => <a href={to} {...rest} />} />;
}
