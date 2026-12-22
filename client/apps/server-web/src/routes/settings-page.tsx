import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { useQuery } from "urql";

import { ADMIN_SETUP_ROUTE, t } from "@volt/web-foundation";

import { useAdminMutation } from "../admin-mutation";
import { AdminDialog, ConfirmDialog } from "../dialog";
import { useReexecuteOnInvalidation } from "../invalidation";
import { ServerLinkDialog, reachabilityLabels, useReachability, useServerLinks, type ServerLink } from "../server-links";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, PageSection, Panel, StatusChip, formatTimestamp } from "../ui";

type ApiKey = { id: string; appName: string; hint: string; createdAtMs: string; lastActivityAtMs: string };

function ServerNamePanel({ name, version }: { name: string; version: string }) {
  const { run, busy, error } = useAdminMutation();
  const [draft, setDraft] = useState(name);
  const [notice, setNotice] = useState("");
  useEffect(() => { setDraft(name); }, [name]);
  return <Panel title={t("This server")}><form className="stack" onSubmit={async event => {
    event.preventDefault();
    setNotice("");
    if (await run("mutation SetServerName($name: String!) { setServerName(name: $name) }", { name: draft.trim() }, ["operations", "audit"])) setNotice(t("Saved."));
  }}>
    <div className="admin-inline-form"><label>{t("Name")}<input required maxLength={64} disabled={busy} value={draft} onChange={event => { setDraft(event.target.value); setNotice(""); }} /></label>
      <button type="submit" className="primary-button" disabled={busy || !draft.trim() || draft.trim() === name}>{busy ? t("Saving…") : t("Save name")}</button></div>
    <p className="field-help">{t("People see this name when they choose a server in their apps.")}</p>
    {error && <p className="error-card" role="alert">{error}</p>}
    <p role="status">{notice}</p>
    <p className="muted-copy">{t("VOLT version {version}", { version })}</p>
  </form></Panel>;
}

function OtherServersPanel() {
  const saved = useServerLinks(true);
  const reachable = useReachability(saved.links.map(link => link.url), true);
  const [editing, setEditing] = useState<ServerLink | "new" | null>(null);
  const [removing, setRemoving] = useState<ServerLink | null>(null);
  return <Panel title={t("Your other VOLT servers")}><div className="stack">
    <p className="muted-copy">{t("Servers you add here appear in the menu, so you can switch with one click. Each one keeps its own libraries, people and sign-in.")}</p>
    {saved.loadError && <p className="error-card" role="alert">{saved.loadError.message}</p>}
    {saved.links.length > 0 && <ul className="settings-list">{saved.links.map(link => {
      const state = reachable[link.url] ?? "checking";
      return <li key={link.url}><span><strong>{link.name}</strong><small>{link.url}</small></span>
        <StatusChip tone={state === "online" ? "good" : state === "offline" ? "warn" : "neutral"}>{t(reachabilityLabels[state])}</StatusChip>
        <span className="row-actions"><a className="secondary-button" href={`${link.url}/admin/`} rel="noreferrer">{t("Open")}</a>
          <button type="button" className="text-button" aria-label={t("Edit {link}", { link: link.name })} onClick={() => { saved.setError(null); setEditing(link); }}>{t("Edit")}</button>
          <button type="button" className="text-button" aria-label={t("Remove {link}", { link: link.name })} onClick={() => { saved.setError(null); setRemoving(link); }}>{t("Remove")}</button></span></li>;
    })}</ul>}
    <div><button type="button" className="secondary-button" disabled={!saved.loaded} onClick={() => { saved.setError(null); setEditing("new"); }}>{t("+ Add server")}</button></div>
    {editing && <ServerLinkDialog {...saved} editing={editing === "new" ? undefined : editing} onClose={() => setEditing(null)} />}
    {removing && <ConfirmDialog title={t("Remove {removing}?", { removing: removing.name })} confirmLabel={t("Remove")} busyLabel={t("Removing…")} busy={saved.busy} error={saved.error}
      body={<p>{t("It’s only taken off this list. The server itself keeps running and nothing on it changes.")}</p>} onClose={() => setRemoving(null)}
      onConfirm={async () => { if (await saved.save(saved.links.filter(link => link.url !== removing.url))) setRemoving(null); }} />}
  </div></Panel>;
}

function ApiKeysPanel() {
  const [result, refresh] = useQuery<{ apiKeys: ApiKey[] }>({ query: "query ApiKeys { apiKeys { id appName hint createdAtMs lastActivityAtMs } }", requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const change = useAdminMutation();
  const [name, setName] = useState("");
  const [created, setCreated] = useState<{ name: string; token: string } | null>(null);
  const [copied, setCopied] = useState("");
  const [removing, setRemoving] = useState<ApiKey | null>(null);
  const keys = result.data?.apiKeys ?? [];
  return <Panel title={t("Keys for other apps")}><div className="stack">
    <p className="muted-copy">{t("Lets tools that work with Jellyfin servers, such as Home Assistant or request apps, talk to this server. A key gives full control, so only hand one to something you trust.")}</p>
    {result.error && <p className="error-card" role="alert">{result.error.message}</p>}
    {keys.length > 0 && <ul className="settings-list">{keys.map(key => <li key={key.id}><span><strong>{key.appName}</strong>
      <small>{t("Ends in {hint} · Made {timestamp} · Last used {timestamp2}", { hint: key.hint, timestamp: formatTimestamp(key.createdAtMs), timestamp2: formatTimestamp(key.lastActivityAtMs) })}</small></span>
      <button type="button" className="text-button" aria-label={t("Delete key for {appName}", { appName: key.appName })} onClick={() => { change.setError(null); setRemoving(key); }}>{t("Delete")}</button></li>)}</ul>}
    <form className="admin-inline-form" aria-label={t("New key")} onSubmit={async event => {
      event.preventDefault();
      const appName = name.trim();
      if (!appName) return;
      const data = await change.run<{ createApiKey: { accessToken: string } }>("mutation CreateApiKey($appName: String!) { createApiKey(appName: $appName) { accessToken } }", { appName }, ["audit"]);
      if (!data) return;
      setCopied("");
      setCreated({ name: appName, token: data.createApiKey.accessToken });
      setName("");
      refresh({ requestPolicy: "network-only" });
    }}><label>{t("App name")}<input required maxLength={64} placeholder="Home Assistant" value={name} disabled={change.busy} onChange={event => setName(event.target.value)} /></label>
      <button type="submit" className="secondary-button" disabled={change.busy || !name.trim()}>{t("Create key")}</button></form>
    {change.error && !removing && <p className="error-card" role="alert">{change.error}</p>}
    {created && <AdminDialog title={t("Key for {created}", { created: created.name })} onClose={() => setCreated(null)} description={t("Copy it now. For safety it’s only shown this once.")}>
      <div className="stack"><input data-autofocus readOnly aria-label={t("New key")} className="secret-value" value={created.token} onFocus={event => event.target.select()} />
        <div className="dialog-actions"><span role="status">{copied}</span><button type="button" className="secondary-button" onClick={async () => {
          // Clipboard access is not offered to pages opened over plain http.
          try { await navigator.clipboard.writeText(created.token); setCopied(t("Copied.")); }
          catch { setCopied(t("Select the key and copy it yourself.")); }
        }}>{t("Copy")}</button><button type="button" className="primary-button" onClick={() => setCreated(null)}>{t("Done")}</button></div></div>
    </AdminDialog>}
    {removing && <ConfirmDialog title={t("Delete the key for {appName}?", { appName: removing.appName })} confirmLabel={t("Delete key")} busyLabel={t("Deleting…")} busy={change.busy} error={change.error}
      body={<p>{t("{appName} stops working with this server straight away.", { appName: removing.appName })}</p>} onClose={() => setRemoving(null)}
      onConfirm={async () => {
        if (await change.run("mutation RevokeApiKey($id: String!) { revokeApiKey(id: $id) }", { id: removing.id }, ["audit"])) {
          setRemoving(null);
          refresh({ requestPolicy: "network-only" });
        }
      }} />}
  </div></Panel>;
}

export function SettingsPage() {
  const [result, refresh] = useQuery<{ serverIdentity: { name: string; version: string }; viewer: { isOwner: boolean } | null }>({
    query: "query ServerSettings { serverIdentity { name version } viewer { isOwner } }", requestPolicy: "cache-and-network",
  });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["operations"], refresh);
  return <PageSection title={t("General")} description={t("This server’s name, your other servers, and keys for other apps.")}>
    {result.error && <div className="error-card" role="alert">{result.error.message}</div>}
    {!result.data ? !result.error && <AdminSkeleton label={t("Loading settings…")} /> : <div className="settings-stack">
      <ServerNamePanel {...result.data.serverIdentity} />
      <Panel title={t("Setup guide")}><p className="muted-copy">{t("Go through libraries, posters, remote access, people and devices again, one step at a time.")}</p><Link className="secondary-button settings-link" to={ADMIN_SETUP_ROUTE}>{t("Setup guide")}</Link></Panel>
      <OtherServersPanel />
      <Panel title={t("Who can join")}><p className="muted-copy">{t("Choose whether people can make their own account, and approve new devices.")}</p><Link className="secondary-button settings-link" to="/admin/clients">{t("Devices and access")}</Link></Panel>
      {result.data.viewer?.isOwner ? <ApiKeysPanel /> : <Panel title={t("Keys for other apps")}><p className="muted-copy">{t("Only the server owner can manage keys.")}</p></Panel>}
    </div>}
  </PageSection>;
}
