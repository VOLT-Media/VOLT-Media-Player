import { foldText, plural, t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { strFromU8, unzipSync } from "fflate";
import { expectGraphqlResult } from "../graphql";
import { useSessionClient } from "../session";

type Repository = {id:string; name:string; version:string; enabled:boolean; builtin?:boolean; addons?:number};
type Addon = {id:string; name:string; version:string; repository?:string; installed?:boolean; visible?:boolean; home?:boolean; update?:boolean};
type Catalogue = {repositories:Repository[]; videos:Addon[]; message:string; working:boolean};
const MANAGE = "mutation($sourceId:String!,$action:String!,$value:String!){manageKodi(sourceId:$sourceId,action:$action,value:$value)}";
const limit = 16 * 1024 * 1024;

/** Read the repository manifest from a ZIP chosen on this device. */
export function readRepository(bytes: Uint8Array) {
  if (bytes.length > limit) throw Error(t("Choose a repository ZIP under 16 MB."));
  const files = unzipSync(bytes, {filter: item =>
    /^repository\.[\w.-]+\/addon\.xml$/.test(item.name) && item.originalSize <= 131072});
  const manifests = Object.values(files);
  if (manifests.length !== 1) throw Error(t("Choose a ZIP containing one Kodi repository manifest."));
  return strFromU8(manifests[0]);
}

/** The server fetches pasted links itself, so sites that block browsers still work. */
export function repositoryLink(address: string) {
  let url: URL;
  try { url = new URL(address.trim()); } catch { throw Error(t("Paste a full repository link, starting with https://")); }
  if (url.protocol !== "https:" || url.username || url.password) throw Error(t("Paste a repository link that starts with https://"));
  return url.href;
}

function Switch({label, help, checked, onChange}: {label:string; help?:string; checked:boolean; onChange:(value:boolean)=>void}) {
  return <label className="toggle-row kodi-switch">
    <input type="checkbox" role="switch" checked={checked} onChange={e => onChange(e.target.checked)} />
    <span><strong>{label}</strong>{help && <small>{help}</small>}</span>
  </label>;
}

export function KodiRepositories({sourceId, name}: {sourceId:string; name:string}) {
  const client = useSessionClient();
  const [data, setData] = useState<Catalogue>();
  const [address, setAddress] = useState("");
  const [file, setFile] = useState<File>();
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function run(action:string, value = "") {
    setBusy(true);
    setError("");
    try {
      if (action === "add") {
        if (file && file.size > limit) throw Error(t("Choose a repository ZIP under 16 MB."));
        value = file ? readRepository(new Uint8Array(await file.arrayBuffer())) : repositoryLink(address);
      }
      const result = await expectGraphqlResult<{manageKodi:Catalogue}, Record<string,string>>(
        client.mutation(MANAGE, {sourceId, action, value}).toPromise());
      setData(result.manageKodi);
      if (action === "add") { setAddress(""); setFile(undefined); }
    } catch (e) {
      setError(e instanceof Error ? e.message : t("The add-on request failed."));
    }
    finally { setBusy(false); }
  }
  useEffect(() => { void run("state"); }, [sourceId]);
  useEffect(() => {
    if (!data?.working || busy || error) return;
    const timer = window.setTimeout(() => void run("state"), 1500);
    return () => window.clearTimeout(timer);
  }, [data, busy, error]);
  const locked = busy || !!data?.working;
  const installed = data?.videos.filter(v => v.installed) ?? [];
  const query = foldText(filter.trim());
  const available = (data?.videos ?? []).filter(v => !v.installed && foldText(`${v.name} ${v.id} ${v.repository ?? ""}`).includes(query));
  const repositories = data?.repositories.filter(r => !r.builtin) ?? [];
  const dependencies = data?.repositories.find(r => r.builtin);
  const updates = installed.filter(v => v.update).length;
  return <section className="tv-settings-card kodi-workspace" aria-busy={locked}>
    <h2>{t("Add-ons · {name}", { name })}</h2>
    {error && <p className="error-card" role="alert">{error}</p>}
    {data?.message && <p role="status" className="kodi-status">{data.message}</p>}
    <form className="kodi-add" onSubmit={e => {e.preventDefault(); void run("add");}}>
      <label>{t("Add a repository by link")}
        <input type="url" inputMode="url" placeholder="https://" value={address} disabled={!!file || locked}
          required={!file} onChange={e => setAddress(e.target.value)} />
      </label>
      <label>{t("Or choose its ZIP file")}<input type="file" accept=".zip" disabled={locked}
        onChange={e => setFile(e.target.files?.[0])} /></label>
      <button className="primary-button" type="submit" disabled={locked}>{t("Add repository")}</button>
      <p className="kodi-help">{t("Paste a repository's ZIP link or the page that links to it. VOLT adds it, then lists its video add-ons here. Add-ons run code on your server, so only add repositories you trust, and make sure you have the rights to what they stream.")}</p>
    </form>
    {!data ? <p role="status">{t("Loading add-ons…")}</p> : <>
      <div className="kodi-counts">{[[t("Repositories"), repositories.length], [t("Installed"), installed.length], [t("Updates"), updates]].map(([label, value]) =>
        <div key={label}><span>{label}</span><strong>{value}</strong></div>)}</div>
      <div className="kodi-columns">
        <section className="kodi-catalogue" aria-labelledby="kodi-installed">
          <h3 id="kodi-installed">{t("Installed add-ons")}</h3>
          {installed.length === 0 && <p>{t("Nothing installed yet. Add a repository, then install an add-on from it.")}</p>}
          <div className="kodi-cards">{installed.map(v => <article className="kodi-card" key={v.id} aria-label={v.name}>
            <strong className="kodi-card-title">{v.name}</strong>
            <small>{v.id} · v{v.version}{v.repository ? ` · ${v.repository}` : ""}</small>
            <Switch label={t("Available to people")} help={t("Lets everyone on this server use it.")} checked={!!v.visible}
              onChange={on => void run(on ? "show" : "hide", v.id)} />
            <Switch label={t("Show on VOLT home screen")} help={t("Adds a row with this add-on's menu to Home.")} checked={!!v.home}
              onChange={on => void run(on ? "home-on" : "home-off", v.id)} />
            {v.update && <button className="secondary-button" disabled={locked} onClick={() => void run("update", v.id)}>{t("Update")}</button>}
          </article>)}</div>
          {data.videos.some(v => !v.installed) && <>
            <h3>{t("Available from your repositories")}</h3>
            <label>{t("Find an add-on")}<input type="search" value={filter} onChange={e => setFilter(e.target.value)} /></label>
            <div className="kodi-cards">{available.slice(0, 60).map(v => <article className="kodi-card" key={v.id} aria-label={v.name}>
              <strong className="kodi-card-title">{v.name}</strong>
              <small>{v.id} · v{v.version}{v.repository ? ` · ${v.repository}` : ""}</small>
              <button className="secondary-button" disabled={locked} onClick={() => void run("install", v.id)}>{t("Install")}</button>
            </article>)}</div>
            {available.length === 0 && <p>{t("No matching add-ons.")}</p>}
            {available.length > 60 && <p>{t("Showing 60 of {count}. Search to narrow the list.", { count: available.length })}</p>}
          </>}
        </section>
        <section className="kodi-repository-tools" aria-labelledby="kodi-repositories">
          <h3 id="kodi-repositories">{t("Repositories")}</h3>
          {repositories.length === 0 && <p>{t("No repositories yet. Paste a link above to add one.")}</p>}
          {repositories.map(repo => <div className="kodi-repository" key={repo.id}>
            <span><strong>{repo.name}</strong><small>{repo.enabled ? plural(repo.addons ?? 0, "{count} video add-on", "{count} video add-ons") : t("Turned off")}</small></span>
            <button disabled={locked} onClick={() => void run(repo.enabled ? "disable" : "enable", repo.id)}>{repo.enabled ? t("Turn off") : t("Turn on")}</button>
            <button disabled={locked} onClick={() => void run("remove", repo.id)} aria-label={t("Remove {repo}", { repo: repo.name })}>{t("Remove")}</button>
          </div>)}
          <button className="secondary-button" disabled={locked || repositories.length === 0} onClick={() => void run("refresh")}>{t("Check for updates")}</button>
          {dependencies && <Switch label={t("Download Python libraries add-ons need")}
            help={t("Uses Kodi's library feed for dependencies only. It adds no add-ons of its own.")}
            checked={dependencies.enabled} onChange={on => void run(on ? "enable" : "disable", dependencies.id)} />}
        </section>
      </div>
    </>}
  </section>;
}
