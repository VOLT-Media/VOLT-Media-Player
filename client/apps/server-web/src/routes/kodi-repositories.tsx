import { useEffect, useState } from "react";
import { strFromU8, unzipSync } from "fflate";
import { expectGraphqlResult } from "../graphql";
import { useSessionClient } from "../session";
import teamCrewManifest from "./team-crew-repository.xml?raw";

type Package = {id:string; name:string; version:string; enabled:boolean; installed?:boolean; visible?:boolean};
type Catalogue = {repositories:Package[]; videos:Package[]; message:string; working:boolean};
const MANAGE = "mutation($sourceId:String!,$action:String!,$value:String!){manageKodi(sourceId:$sourceId,action:$action,value:$value)}";
const limit = 16 * 1024 * 1024;

export function readRepository(bytes: Uint8Array) {
  if (bytes.length > limit) throw Error("Choose a repository ZIP under 16 MB.");
  const files = unzipSync(bytes, {filter: item =>
    /^repository\.[\w.-]+\/addon\.xml$/.test(item.name) && item.originalSize <= 131072});
  const manifests = Object.values(files);
  if (manifests.length !== 1) throw Error("Choose a ZIP containing one Kodi repository manifest.");
  return strFromU8(manifests[0]);
}

async function download(url: URL) {
  if (url.protocol !== "https:" || url.username || url.password) throw Error("Enter an HTTPS repository address.");
  const response = await fetch(url, {credentials:"omit", referrerPolicy:"no-referrer", signal:AbortSignal.timeout(30000)});
  if (!response.ok || !response.body) throw Error("Download failed. You can also choose the repository ZIP.");
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const {done, value} = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > limit) {
      await reader.cancel();
      throw Error("Repository download exceeds 16 MB.");
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
  return bytes;
}

export async function manifestFromAddress(address: string) {
  const url = new URL(address);
  if (url.href === "https://team-crew.github.io/") return teamCrewManifest;
  const bytes = await download(url);
  if (bytes[0] === 0x50 && bytes[1] === 0x4b) return readRepository(bytes);
  const page = new DOMParser().parseFromString(new TextDecoder().decode(bytes), "text/html");
  const links = Array.from(page.querySelectorAll("a[href]"), a => new URL(a.getAttribute("href")!, url))
    .filter(link => link.origin === url.origin && /\/repository\.[^/]+\.zip$/i.test(link.pathname));
  if (links.length !== 1) throw Error("Enter the direct repository ZIP URL or choose its ZIP file.");
  return readRepository(await download(links[0]));
}

export function KodiRepositories({sourceId, name}: {sourceId:string; name:string}) {
  const client = useSessionClient();
  const [data, setData] = useState<Catalogue>();
  const [address, setAddress] = useState("https://team-crew.github.io/");
  const [file, setFile] = useState<File>();
  const [selectedId, setSelectedId] = useState("");
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState("");
  const [error, setError] = useState("");
  async function run(action:string, value = "") {
    setBusy(true);
    setError("");
    setProgress(action === "add" ? "Reading repository details…" : "");
    try {
      if (action === "add") {
        if (file && file.size > limit) throw Error("Choose a repository ZIP under 16 MB.");
        value = file ? readRepository(new Uint8Array(await file.arrayBuffer())) : await manifestFromAddress(address);
        setProgress("Adding repository to the Volt server…");
      }
      const result = await expectGraphqlResult<{manageKodi:Catalogue}, Record<string,string>>(
        client.mutation(MANAGE, {sourceId, action, value}).toPromise());
      setData(result.manageKodi);
      if (action === "add" && !file) setAddress("");
    } catch (e) {
      setError(action === "add" && e instanceof Error && /timeout|timed out/i.test(e.name + e.message)
        ? "Adding the repository timed out. Reload the catalogue to check whether it was saved. If it is missing, retry or choose the repository ZIP."
        : e instanceof Error ? e.message : "Kodi management request failed.");
    }
    finally { setBusy(false); setProgress(""); }
  }
  useEffect(() => {
    if (!data?.working || busy || error) return;
    const timer = window.setTimeout(() => void run("state"), 1500);
    return () => window.clearTimeout(timer);
  }, [data, busy, error]);
  const selected = data?.videos.find(item => item.id === selectedId);
  return <section className="tv-settings-card kodi-workspace">
    <h2>Kodi repositories · {name}</h2>
    {error && <p className="error-card" role="alert">{error}</p>}
    {(progress || data?.message) && <p role="status">{progress || data?.message}</p>}
    <fieldset className="dialog-fields" disabled={busy || (data?.working && !error)}>
      <button className="secondary-button" onClick={() => void run("state")}>{data ? "Reload catalogue" : "Manage repositories"}</button>
      {data && <>
        <div className="kodi-counts">{[["Repositories", data.repositories.length],["Installed",data.videos.filter(v=>v.installed).length],["Visible add-ons",data.videos.filter(v=>v.installed && v.visible).length]].map(([label,value])=><div key={label}><span>{label}</span><strong>{value}</strong></div>)}</div>
        <div className="kodi-columns"><section className="kodi-repository-tools"><h3>Repositories</h3>
        <form className="stack" onSubmit={e => {e.preventDefault(); void run("add");}}>
          <label>Repository page or ZIP URL<input type="url" placeholder="https://team-crew.github.io/" value={address}
            disabled={!!file} required={!file} onChange={e => setAddress(e.target.value)}/></label>
          <label>Or choose a repository ZIP<input type="file" accept=".zip" onChange={e => setFile(e.target.files?.[0])}/></label>
          <button className="primary-button" type="submit">Add repository</button>
        </form>
        <button className="secondary-button" onClick={() => void run("refresh")}>Refresh repositories</button>
        {data.repositories.map(repo => <div className="tv-settings-heading" key={repo.id}>
          <span>{repo.name} · {repo.version} · {repo.enabled ? "Enabled" : "Disabled"}</span>
          <button onClick={() => void run(repo.enabled ? "disable" : "enable", repo.id)}>{repo.enabled ? "Disable" : "Enable"}</button>
          {repo.id !== "volt.python-libraries" && <button onClick={() => void run("remove", repo.id)}>Remove repository</button>}
        </div>)}
        </section><section className="kodi-catalogue"><h3>Video add-ons</h3>
        <label>Find an add-on<input type="search" value={filter} onChange={e => setFilter(e.target.value)}/></label>
        {[true,false].map(installed => {
          const videos = data.videos.filter(v => Boolean(v.installed) === installed &&
            (v.name + v.id).toLowerCase().includes(filter.trim().toLowerCase()));
          if (!videos.length) return null;
          return <section className="kodi-cards" key={String(installed)}><h4>{installed ? "Installed on this server" : "Available to install"} ({videos.length})</h4>{videos.map(v =>
          <div className="kodi-card" key={v.id}><button type="button" className="kodi-card-title" aria-pressed={selectedId===v.id} onClick={()=>setSelectedId(v.id)}>{v.name}</button><small>{v.version}</small>
            {installed && <span>{v.visible ? "Visible to clients" : "Hidden from clients"}</span>}
            <button onClick={() => void run(!v.installed ? "install" : v.visible ? "hide" : "show", v.id)}>
              {!v.installed ? "Install" : v.visible ? "Hide from clients" : "Show to clients"}</button>
          </div>)}</section>;
        })}
        {!data.videos.some(v => (v.name + v.id).toLowerCase().includes(filter.trim().toLowerCase())) &&
          <p>{filter ? "No matching add-ons." : "Refresh repositories to load available add-ons."}</p>}
        </section></div>
        {selected && <section className="kodi-selection"><h3>{selected.name}</h3><p>{selected.id} · {selected.version}</p><p>{selected.installed ? selected.visible ? "Installed · visible to clients" : "Installed · hidden from clients" : "Available to install"}</p></section>}
      </>}
    </fieldset>
  </section>;
}
