import { useEffect, useState, type FormEvent } from "react";
import { useQuery } from "urql";
import { Link } from "react-router-dom";

import { useAdminMutation } from "../admin-mutation";
import { AdminDialog, ConfirmDialog } from "../dialog";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, StatusChip, formatTimestamp } from "../ui";
import { OwnerOnly } from "./owner-only";
import "./connections.css";
import "./requests-page.css";

export const ADMIN_REQUESTS_ROUTE = "/admin/requests";

type Kind = "movie" | "series";
type Person = { userId: string; name: string; askedAtMs: number; arrived: boolean; cannotSeeIt: boolean };
export type TitleRequest = {
  id: string; kind: Kind; title: string; year: number | null; overview: string | null; posterUrl: string | null;
  state: "waiting" | "approved" | "declined" | "arrived"; reason: string | null;
  sendState: "waiting" | "sent" | "failed" | null; sendNote: string | null; nextSendAtMs: number | null;
  createdAtMs: number; updatedAtMs: number; people: Person[];
};
export type LinkedService = {
  kind: Kind; url: string; allowHomeNetwork: boolean; qualityProfileId: number; rootFolder: string; monitor: string; searchNow: boolean;
};
export type RequestDesk = { accepting: boolean; canSearch: boolean; requests: TitleRequest[]; services: LinkedService[] };
type Check = { version: string; qualityProfiles: Array<{ id: number; name: string }>; rootFolders: Array<{ path: string; freeBytes: number | null }> };

const DESK = "query TitleRequestDesk { titleRequestDesk }";
const APPROVE = "mutation ApproveTitleRequest($id: String!, $send: Boolean!) { approveTitleRequest(id: $id, send: $send) }";
const DECLINE = "mutation DeclineTitleRequest($id: String!, $reason: String) { declineTitleRequest(id: $id, reason: $reason) }";
const SEND = "mutation SendTitleRequest($id: String!) { sendTitleRequest(id: $id) }";
const FINISH = "mutation FinishTitleRequest($id: String!) { finishTitleRequest(id: $id) }";
const REMOVE = "mutation RemoveTitleRequest($id: String!) { removeTitleRequest(id: $id) }";
const ACCEPT = "mutation SetAcceptingTitleRequests($accepting: Boolean!) { setAcceptingTitleRequests(accepting: $accepting) }";
const CHECK = "mutation CheckRequestService($input: RequestServiceInput!) { checkRequestService(input: $input) }";
const SAVE = "mutation SaveRequestService($input: RequestServiceInput!) { saveRequestService(input: $input) }";
const UNLINK = "mutation RemoveRequestService($kind: TitleRequestKind!) { removeRequestService(kind: $kind) }";

const SERVICES: Record<Kind, { name: string; titles: string; port: string; monitorLabel: string; monitors: Array<[value: string, label: string]> }> = {
  movie: { name: "Radarr", titles: "Movies", port: "7878", monitorLabel: "Start looking for a movie", monitors: [
    ["released", "When it’s out to buy or stream"], ["inCinemas", "When it’s in cinemas"], ["announced", "As soon as it’s announced"],
  ] },
  series: { name: "Sonarr", titles: "Shows", port: "8989", monitorLabel: "Episodes to get", monitors: [
    ["all", "All of them"], ["future", "Only new ones from now on"], ["firstSeason", "The first season"], ["lastSeason", "The last season"], ["pilot", "Only the first episode"],
  ] },
};
const KINDS = ["movie", "series"] as const;

const list = new Intl.ListFormat("en", { type: "conjunction" });
const named = (request: TitleRequest) => request.year ? `${request.title} (${request.year})` : request.title;
const space = (bytes: number | null) => bytes === null ? "" : `, ${Math.round(bytes / 1024 ** 3).toLocaleString()} GB free`;

export function RequestsPage() {
  return <PageSection title="Requests" description="People ask for movies and shows in the player. You approve or decline, and VOLT tells them when a title arrives.">
    <OwnerOnly reason="Requests can start downloads on your other devices, so they aren’t shared with other administrators."><Requests /></OwnerOnly>
  </PageSection>;
}

type Open = { kind: "decline" | "remove" | "finish"; request: TitleRequest } | { kind: "service" | "unlink"; service: Kind };

function Requests() {
  const [result, reload] = useQuery<{ titleRequestDesk: RequestDesk }>({ query: DESK, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const change = useAdminMutation();
  const [open, setOpen] = useState<Open | null>(null);
  const refresh = () => reload({ requestPolicy: "network-only" });
  useEffect(() => {
    const timer = window.setInterval(() => reload({ requestPolicy: "network-only" }), 10_000);
    return () => window.clearInterval(timer);
  }, [reload]);

  const desk = result.data?.titleRequestDesk;
  if (!desk) {
    return result.error ? <EmptyCatalogState title="Requests couldn’t be loaded" body="Check the connection to the server and reload this page." /> : <AdminSkeleton label="Loading requests…" />;
  }
  const show = (next: Open) => { change.setError(null); setOpen(next); };
  async function run(query: string, variables: Record<string, unknown>) {
    if (await change.run(query, variables, [])) setOpen(null);
    refresh();
  }
  const groups = [
    { title: "Waiting for your answer", requests: desk.requests.filter(request => request.state === "waiting") },
    { title: "Approved", requests: desk.requests.filter(request => request.state === "approved") },
    { title: "Finished", requests: desk.requests.filter(request => request.state === "arrived" || request.state === "declined") },
  ];

  return <div className="connections">
    {!desk.canSearch && <div className="error-card" role="status">People can’t look up titles yet. Add a TMDB key under <Link to="/admin/titles">Titles &amp; artwork</Link> first.</div>}
    <label className="connection-checkbox request-switch"><input type="checkbox" role="switch" checked={desk.accepting} disabled={change.busy}
      onChange={event => void run(ACCEPT, { accepting: event.target.checked })} /><span>People can ask for movies and shows</span></label>
    {change.error && !open && <div className="error-card" role="alert">{change.error}</div>}

    {desk.requests.length === 0 ? <EmptyCatalogState title="No requests yet" body="People find Requests in the menu under their name, and below the results when they search." />
      : groups.filter(group => group.requests.length).map(group => <section key={group.title} aria-label={group.title}>
        <h2 className="request-group">{group.title}</h2>
        <ul className="connection-list">{group.requests.map(request => <Request key={request.id} request={request} linked={desk.services.some(service => service.kind === request.kind)}
          busy={change.busy} onRun={run} onOpen={kind => show({ kind, request })} />)}</ul>
      </section>)}

    <section aria-label="Radarr and Sonarr">
      <h2 className="request-group">Radarr and Sonarr</h2>
      <p className="muted-copy">If you run these yourself, VOLT can hand approved requests to them. Without them, add the files to a library yourself and VOLT notices.</p>
      <ul className="connection-list request-services">{KINDS.map(kind => {
        const linked = desk.services.find(service => service.kind === kind);
        const { name, titles } = SERVICES[kind];
        return <li key={kind} aria-label={name}>
          <div className="connection-heading"><h2>{name}</h2><StatusChip tone={linked ? "good" : "neutral"}>{linked ? "Linked" : "Not linked"}</StatusChip></div>
          <p className="muted-copy">{titles}{linked && <><br />{linked.url}<br />{linked.rootFolder}</>}</p>
          <div className="connection-actions">
            <button type="button" className="secondary-button" onClick={() => show({ kind: "service", service: kind })}>{linked ? `Change ${name}` : `Link ${name}`}</button>
            {linked && <button type="button" className="secondary-button secondary-button--danger" onClick={() => show({ kind: "unlink", service: kind })}>Unlink {name}</button>}
          </div>
        </li>;
      })}</ul>
    </section>

    {open?.kind === "decline" && <DeclineDialog request={open.request} busy={change.busy} error={change.error} onClose={() => setOpen(null)}
      onDecline={reason => void run(DECLINE, { id: open.request.id, reason: reason || null })} />}
    {open?.kind === "remove" && <ConfirmDialog title={`Remove the request for ${open.request.title}?`} confirmLabel="Remove" busyLabel="Removing…"
      body={<p>It disappears for everybody who asked, and VOLT won’t tell them when it arrives. Nothing changes in your libraries, Radarr or Sonarr.</p>}
      busy={change.busy} error={change.error} onClose={() => setOpen(null)} onConfirm={() => void run(REMOVE, { id: open.request.id })} />}
    {open?.kind === "finish" && <ConfirmDialog title={`Is ${open.request.title} ready to watch?`} confirmLabel="Tell them" busyLabel="Telling them…"
      body={<p>VOLT does this by itself for titles it recognises. Use this only if it’s in a library under another name.</p>}
      busy={change.busy} error={change.error} onClose={() => setOpen(null)} onConfirm={() => void run(FINISH, { id: open.request.id })} />}
    {open?.kind === "unlink" && <ConfirmDialog title={`Unlink ${SERVICES[open.service].name}?`} confirmLabel="Unlink" busyLabel="Unlinking…"
      body={<p>VOLT forgets its address and API key. What it’s already looking for stays there.</p>}
      busy={change.busy} error={change.error} onClose={() => setOpen(null)} onConfirm={() => void run(UNLINK, { kind: open.service.toUpperCase() })} />}
    {open?.kind === "service" && <ServiceDialog kind={open.service} linked={desk.services.find(service => service.kind === open.service) ?? null}
      onClose={() => setOpen(null)} onSaved={() => { setOpen(null); refresh(); }} />}
  </div>;
}

function progress(request: TitleRequest) {
  const { name } = SERVICES[request.kind];
  if (request.state === "arrived") return { tone: "good", label: "In your library" } as const;
  if (request.state === "declined") return { tone: "neutral", label: "Declined" } as const;
  if (request.state === "waiting") return { tone: "accent", label: "New" } as const;
  if (request.sendState === "sent") return { tone: "good", label: `Sent to ${name}` } as const;
  if (request.sendState === "waiting") return { tone: "warn", label: `Sending to ${name}` } as const;
  if (request.sendState === "failed") return { tone: "bad", label: `Not sent to ${name}` } as const;
  return { tone: "warn", label: "Add it to a library" } as const;
}

function Request({ request, linked, busy, onRun, onOpen }: {
  request: TitleRequest; linked: boolean; busy: boolean;
  onRun: (query: string, variables: Record<string, unknown>) => Promise<void>; onOpen: (kind: "decline" | "remove" | "finish") => void;
}) {
  const { name } = SERVICES[request.kind];
  const { tone, label } = progress(request);
  const hidden = request.people.filter(person => person.cannotSeeIt).map(person => person.name);
  const { id } = request;
  return <li className="request-entry" aria-label={request.title}>
    {request.posterUrl ? <img src={request.posterUrl} alt="" loading="lazy" /> : <span className="request-blank" aria-hidden="true">{request.title.slice(0, 1)}</span>}
    <div>
      <div className="connection-heading"><h3>{named(request)}</h3><StatusChip tone={tone}>{label}</StatusChip></div>
      <p className="muted-copy">{request.kind === "movie" ? "Movie" : "Show"} · Asked for by {list.format(request.people.map(person => person.name))} · {formatTimestamp(request.createdAtMs)}</p>
      {request.overview && <p className="request-overview">{request.overview}</p>}
      {request.reason && <p>Your reason: {request.reason}</p>}
      {request.sendNote && <p>{request.sendNote}{request.sendState === "waiting" && request.nextSendAtMs ? ` VOLT tries again at ${formatTimestamp(request.nextSendAtMs)}.` : ""}</p>}
      {hidden.length > 0 && <p>It’s here, but these people can’t see that library: {list.format(hidden)}. <Link to="/admin/users">Change what they can see</Link></p>}
      <div className="connection-actions">
        {(request.state === "waiting" || request.state === "declined") && <>
          <button type="button" className={request.state === "waiting" ? "primary-button" : "secondary-button"} disabled={busy} onClick={() => void onRun(APPROVE, { id, send: true })}>{linked ? `Approve and send to ${name}` : "Approve"}</button>
          {linked && <button type="button" className="secondary-button" disabled={busy} onClick={() => void onRun(APPROVE, { id, send: false })}>Approve only</button>}
        </>}
        {request.state === "waiting" && <button type="button" className="secondary-button" onClick={() => onOpen("decline")}>Decline…</button>}
        {request.state === "approved" && linked && request.sendState !== "sent" && <button type="button" className={request.sendState === "failed" ? "primary-button" : "secondary-button"} disabled={busy}
          onClick={() => void onRun(SEND, { id })}>{request.sendState ? "Try again now" : `Send to ${name}`}</button>}
        {request.state === "approved" && <button type="button" className="secondary-button" onClick={() => onOpen("finish")}>Mark as added…</button>}
        {request.state !== "waiting" && <button type="button" className="secondary-button secondary-button--danger" onClick={() => onOpen("remove")}>Remove…</button>}
      </div>
    </div>
  </li>;
}

function DeclineDialog({ request, busy, error, onClose, onDecline }: {
  request: TitleRequest; busy: boolean; error: string | null; onClose: () => void; onDecline: (reason: string) => void;
}) {
  const [reason, setReason] = useState("");
  return <AdminDialog title={`Decline ${request.title}?`} busy={busy} onClose={onClose}>
    <form onSubmit={event => { event.preventDefault(); onDecline(reason.trim()); }}>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>Reason (optional)<textarea rows={3} maxLength={300} value={reason} onChange={event => setReason(event.target.value)} aria-describedby="decline-help" /></label>
        <p className="field-help" id="decline-help">Everybody who asked sees this.</p>
        {error && <div className="error-card" role="alert">{error}</div>}
        <div className="dialog-actions">
          <button type="button" className="secondary-button" onClick={onClose}>Cancel</button>
          <button type="submit" className="primary-button">Decline</button>
        </div>
      </fieldset>
    </form>
  </AdminDialog>;
}

function ServiceDialog({ kind, linked, onClose, onSaved }: { kind: Kind; linked: LinkedService | null; onClose: () => void; onSaved: () => void }) {
  const { name, port, monitorLabel, monitors } = SERVICES[kind];
  const change = useAdminMutation();
  const [url, setUrl] = useState(linked?.url ?? "");
  const [apiKey, setApiKey] = useState("");
  const [allowHomeNetwork, setAllowHomeNetwork] = useState(linked?.allowHomeNetwork ?? true);
  const [offered, setOffered] = useState<Check | null>(null);
  const [profile, setProfile] = useState(linked?.qualityProfileId ?? 0);
  const [folder, setFolder] = useState(linked?.rootFolder ?? "");
  const [monitor, setMonitor] = useState(linked?.monitor ?? monitors[0][0]);
  const [searchNow, setSearchNow] = useState(linked?.searchNow ?? true);
  // The saved key is never shown, and only works for the address it was saved with.
  const keepsKey = linked !== null && url.trim() === linked.url;
  const connection = () => ({ kind: kind.toUpperCase(), url: url.trim(), apiKey: apiKey.trim() || null, allowHomeNetwork });

  async function check() {
    const checked = await change.run<{ checkRequestService: Check }>(CHECK, { input: connection() }, []);
    if (!checked) return;
    const { qualityProfiles, rootFolders } = checked.checkRequestService;
    setOffered(checked.checkRequestService);
    setProfile(current => (qualityProfiles.find(item => item.id === current) ?? qualityProfiles[0])?.id ?? 0);
    setFolder(current => (rootFolders.find(item => item.path === current) ?? rootFolders[0])?.path ?? "");
  }
  useEffect(() => { if (linked) void check(); }, []);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!offered) return check();
    if (await change.run(SAVE, { input: { ...connection(), qualityProfileId: profile, rootFolder: folder, monitor, searchNow } }, [])) onSaved();
  }
  const edit = <T,>(set: (value: T) => void) => (value: T) => { set(value); setOffered(null); change.setError(null); };

  return <AdminDialog wide title={linked ? `Change ${name}` : `Link ${name}`} busy={change.busy} onClose={onClose}>
    <form onSubmit={submit}>
      <fieldset className="dialog-fields" disabled={change.busy}>
        <label>Address<input required type="url" maxLength={2048} value={url} onChange={event => edit(setUrl)(event.target.value)} placeholder={`http://192.168.1.20:${port}`} autoCapitalize="none" spellCheck={false} /></label>
        <label>API key<input required={!keepsKey} type="password" autoComplete="off" maxLength={200} value={apiKey} onChange={event => edit(setApiKey)(event.target.value)}
          placeholder={keepsKey ? "Saved. Leave empty to keep it" : ""} aria-describedby="service-key-help" /></label>
        <p className="field-help" id="service-key-help">In {name}, open Settings and then General to find it.</p>
        <label className="connection-checkbox"><input type="checkbox" checked={allowHomeNetwork} onChange={event => edit(setAllowHomeNetwork)(event.target.checked)} /><span>This is a device at home</span></label>
        {offered && <>
          <p role="status" className="connection-result">Connected to {name} {offered.version}.</p>
          {offered.rootFolders.length === 0 && <div className="error-card" role="alert">{name} has no folder to save titles in yet. Add a root folder there, then check again.</div>}
          <label>Quality<select value={profile} onChange={event => setProfile(Number(event.target.value))}>{offered.qualityProfiles.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>
          <label>Folder<select value={folder} aria-describedby="service-folder-help" onChange={event => setFolder(event.target.value)}>{offered.rootFolders.map(item => <option key={item.path} value={item.path}>{item.path}{space(item.freeBytes)}</option>)}</select></label>
          <p className="field-help" id="service-folder-help">Choose one that a VOLT library also reads, or new titles won’t show up here.</p>
          <label>{monitorLabel}<select value={monitor} onChange={event => setMonitor(event.target.value)}>{monitors.map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label>
          <label className="connection-checkbox"><input type="checkbox" checked={searchNow} onChange={event => setSearchNow(event.target.checked)} /><span>Search as soon as a request is approved</span></label>
        </>}
        {change.error && <div className="error-card" role="alert">{change.error}</div>}
        <div className="dialog-actions">
          <button type="button" className="secondary-button" onClick={onClose}>Cancel</button>
          {offered ? <button type="submit" className="primary-button" disabled={!folder || !profile}>{change.busy ? "Saving…" : "Save"}</button>
            : <button type="submit" className="primary-button">{change.busy ? "Connecting…" : "Connect"}</button>}
        </div>
      </fieldset>
    </form>
  </AdminDialog>;
}
