import qrcode from "qrcode-generator";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { useQuery } from "urql";

import { ADMIN_OPERATIONS_ROUTE, ADMIN_SETUP_ROUTE, browserDeviceId, msg, plural, t, type AuthSnapshot } from "@volt/web-foundation";

import { rich } from "@volt/web-ui";

import { useAdminMutation } from "../admin-mutation";
import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import { MediaToolsNotice } from "../media-tools";
import { useHandleGraphqlError } from "../session";
import { rememberShareAddress, shareAddressOrigin, shareAddressProblem, startingShareAddress } from "../share-address";
import { AdminSkeleton, FullPageMessage, Panel, StatusChip } from "../ui";
import { AddLibraryDialog } from "./add-library-dialog";
import { AddPersonDialog } from "./add-person-dialog";
import { libraryKindLabel } from "./library-access-fields";
import { createManagedLibrary } from "./library-management";
import { REMOTE_ACCESS_QUERY, RemoteAccessContent, type RemoteAccess } from "./remote-access-page";
import { SETUP_STEPS, UPDATE_SETUP_GUIDE, serverStep, useSetupGuide, wasVisited, type SetupGuide, type SetupStepId } from "./setup-guide";
import { SOURCES_QUERY, SourcesPanel, type Sources } from "./titles-page";
import { InviteButton, UserInvitesPanel } from "./user-invites";
import chargedPlay from "../../../../../resources/brand/volt-mark.svg";
import "./setup-page.css";

const REFRESH_MS = 4_000;

const STEP_TEXT: Record<SetupStepId, { menu: string; title: string; intro: string }> = {
  name: { menu: msg("Name"), title: msg("Name your server"), intro: msg("Your owner account is ready. These steps get everything else going. You can skip any of them and come back later.") },
  libraries: { menu: msg("Libraries"), title: msg("Add your films, shows and music"), intro: msg("Tell VOLT which folders to look in. Your files are never moved or changed.") },
  artwork: { menu: msg("Posters"), title: msg("Get posters and descriptions"), intro: msg("VOLT looks up each title to show its poster, description and cast.") },
  "remote-access": { menu: msg("Away from home"), title: msg("Watch away from home"), intro: msg("This is optional. VOLT works at home without it, and nothing is open to the internet until you turn it on.") },
  people: { menu: msg("People"), title: msg("Share it with your household"), intro: msg("Everyone gets their own account, with their own history and list. You choose which libraries they can see.") },
  devices: { menu: msg("TVs and phones"), title: msg("Connect a TV or phone"), intro: msg("Any device on your home network can watch. You approve each new one, so strangers can’t connect.") },
};

type Client = { id: string; clientDeviceId: string; name: string; platform: string; state: string; pairingCode: string | null };
type Library = { root: { id: string; name: string; path: string; collectionType: string | null }; ingestCounts: { total: number } };
type Overview = {
  serverIdentity: { name: string };
  viewer: { isOwner: boolean } | null;
  users: Array<{ id: string; displayName: string; username: string; role: string }>;
  accountLinks: Array<{ kind: string; usedCount: number; maxUses: number }>;
  clients: Client[];
  libraryRootPipelineSummaries: Library[];
};

const OVERVIEW_QUERY = `query SetupOverview {
  serverIdentity { name }
  viewer { isOwner }
  users { id displayName username role }
  accountLinks { kind usedCount maxUses }
  clients { id clientDeviceId name platform state pairingCode }
  libraryRootPipelineSummaries { root { id name path collectionType } ingestCounts { total } }
}`;

/** Browsers report "web"; apps name what they run on. */
const deviceKind = (client: Client) => client.platform.toLowerCase() === "web" ? t("Browser") : client.platform.replaceAll("_", " ");

function isStep(value: string | null): value is SetupStepId {
  return (SETUP_STEPS as readonly string[]).includes(value ?? "");
}

/** Walks the owner of a new server from an empty install to something people can watch. */
export function SetupPage({ auth }: { auth: AuthSnapshot }) {
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const [guideResult, refreshGuide] = useSetupGuide();
  const [overviewResult, refreshOverview] = useQuery<Overview>({ query: OVERVIEW_QUERY, requestPolicy: "network-only" });
  const overview = overviewResult.data;
  const owner = overview?.viewer?.isOwner === true;
  const [sourcesResult] = useQuery<{ metadataSources: Sources }>({ query: SOURCES_QUERY, requestPolicy: "network-only" });
  const [remoteResult] = useQuery<{ remoteAccess: RemoteAccess }>({ query: REMOTE_ACCESS_QUERY, pause: !owner, requestPolicy: "network-only" });
  useHandleGraphqlError(guideResult.error, overviewResult.error);
  useReexecuteOnInvalidation(["library", "identity", "operations"], refreshOverview);

  const progress = useAdminMutation();
  const [saved, setSaved] = useState<SetupGuide>();
  const guide = saved ?? guideResult.data?.setupGuide;
  const save = async (change: { visited?: string; finished?: boolean }) => {
    const data = await progress.run<{ updateSetupGuide: SetupGuide }>(UPDATE_SETUP_GUIDE, change, []);
    if (data) setSaved(data.updateSetupGuide);
    return data !== null;
  };

  const opened = useRef(false);
  useEffect(() => {
    // Remembering that it was opened keeps the dashboard from sending people here again.
    if (!guide || guide.started || opened.current) return;
    opened.current = true;
    void save({});
  }, [guide]);

  const requested = params.get("step");
  const showSummary = requested === "done" || (!isStep(requested) && (guide?.finished || SETUP_STEPS.every(step => wasVisited(guide, step))));
  const step = isStep(requested) ? requested : SETUP_STEPS.find(candidate => !wasVisited(guide, candidate)) ?? SETUP_STEPS[0];
  const view = showSummary ? "done" : step;

  const heading = useRef<HTMLHeadingElement>(null);
  const lastView = useRef<string | null>(null);
  const ready = Boolean(guide && overview);
  useEffect(() => {
    if (!ready) return;
    if (lastView.current && lastView.current !== view) {
      heading.current?.focus();
      window.scrollTo?.(0, 0);
    }
    lastView.current = view;
  }, [view, ready]);

  // New files, devices and accounts show up without anyone pressing refresh.
  useEffect(() => {
    if (view !== "libraries" && view !== "devices" && view !== "people") return;
    const timer = window.setInterval(() => refreshOverview({ requestPolicy: "network-only" }), REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [view, refreshOverview]);

  if (!guide || !overview) {
    if (!guideResult.error && !overviewResult.error) return <main className="admin-session-loading"><AdminSkeleton label={t("Loading setup…")} /></main>;
    return <main className="admin-access-message">
      <FullPageMessage title={t("Setup couldn’t be loaded")} body={t("Check the connection to the server and try again.")} />
      <button type="button" className="primary-button" onClick={() => { refreshGuide({ requestPolicy: "network-only" }); refreshOverview({ requestPolicy: "network-only" }); }}>{t("Try again")}</button>
      <Link className="secondary-button" to={ADMIN_OPERATIONS_ROUTE} state={{ fromSetup: true }}>{t("Open the dashboard")}</Link>
    </main>;
  }

  const sources = sourcesResult.data?.metadataSources;
  const remote = remoteResult.data?.remoteAccess;
  const thisDevice = browserDeviceId();
  const otherDevices = overview.clients.filter(client => client.state === "APPROVED" && client.clientDeviceId !== thisDevice);
  const waitingDevices = overview.clients.filter(client => client.state === "PENDING");
  const libraries = overview.libraryRootPipelineSummaries;
  const openInvites = overview.accountLinks.filter(link => link.kind === "INVITE" && link.usedCount < link.maxUses).length;
  const others = overview.users.length - 1;

  /** What each step has led to, or null while there is nothing to show for it. */
  const results: Record<SetupStepId, string | null> = {
    name: wasVisited(guide, "name") ? overview.serverIdentity.name : null,
    libraries: libraries.length ? plural(libraries.length, "{count} library", "{count} libraries") : null,
    artwork: sources?.smgReady || sources?.tmdbReady ? t("Connected") : null,
    "remote-access": remote && remote.mode !== "off" ? t("Turned on") : wasVisited(guide, "remote-access") ? t("Only at home") : null,
    people: others > 0 ? plural(others, "{count} other person", "{count} other people") : openInvites ? plural(openInvites, "{count} open invite", "{count} open invites") : null,
    devices: otherDevices.length ? plural(otherDevices.length, "{count} device connected", "{count} devices connected") : null,
  };

  const go = (next: SetupStepId | "done") => { progress.setError(null); setParams({ step: next }); };
  const index = SETUP_STEPS.indexOf(step);
  const next = async () => {
    const last = guide.finished || index === SETUP_STEPS.length - 1;
    if (await save({ visited: serverStep(step), ...(last ? { finished: true } : {}) })) go(last ? "done" : SETUP_STEPS[index + 1]!);
  };
  // Once setup is finished, its steps are opened one at a time from the summary.
  const actions = (label: string, onNext: () => void = () => void next(), busy = false) => <div className="setup-actions">
    {index > 0 && !guide.finished && <button type="button" className="secondary-button" disabled={busy || progress.busy} onClick={() => go(SETUP_STEPS[index - 1]!)}>{t("Back")}</button>}
    <button type="button" className="primary-button" disabled={busy || progress.busy} onClick={onNext}>{guide.finished ? t("Done") : label}</button>
  </div>;
  const continueOrSkip = actions(results[step] ? t("Continue") : t("Skip for now"));

  const content: Record<SetupStepId, () => ReactNode> = {
    name: () => <NameStep name={overview.serverIdentity.name} actions={actions} onNext={next} />,
    libraries: () => <>
      <LibrariesStep auth={auth} libraries={libraries} />
      {continueOrSkip}
    </>,
    artwork: () => <>
      <SourcesPanel canEdit />
      {continueOrSkip}
    </>,
    "remote-access": () => <>
      <RemoteAccessContent />
      {actions(!owner || (remote && remote.mode !== "off") ? t("Continue") : t("Keep it at home only"))}
    </>,
    people: () => <>
      <PeopleStep people={overview.users} ownId={auth.viewer?.profile.id} />
      {continueOrSkip}
    </>,
    devices: () => <>
      <DevicesStep homeNetworkHost={guide.homeNetworkHost} awayUrl={remote?.mode !== "off" ? remote?.url ?? null : null} waiting={waitingDevices} connected={otherDevices} />
      {actions(results.devices ? t("Finish") : t("Skip and finish"))}
    </>,
  };

  return <div className="app-shell setup-shell">
    <a className="skip-link" href="#setup-content">{t("Skip to content")}</a>
    <aside className="sidebar admin-rail setup-rail">
      <span className="admin-brand"><img className="charged-play" src={chargedPlay} alt="" /><span><strong>VOLT</strong><small>{t("Server setup")}</small></span></span>
      <nav aria-label={t("Setup steps")}>
        <p className="setup-count" aria-hidden="true">{guide.finished ? t("All steps") : t("Step {number} of {total}", { number: index + 1, total: SETUP_STEPS.length })}</p>
        <ol className="setup-menu">{SETUP_STEPS.map((item, position) => {
          const state = results[item] ? "done" : wasVisited(guide, item) ? "skipped" : "open";
          return <li key={item}><Link className={view === item ? "nav-link current" : "nav-link"} data-state={state}
            to={`${ADMIN_SETUP_ROUTE}?step=${item}`} aria-current={view === item ? "step" : undefined}>
            <i aria-hidden="true">{state === "done" ? "✓" : position + 1}</i>
            <span>{t(STEP_TEXT[item].menu)}{state !== "open" && <small>{state === "done" ? <span className="sr-only">{t("Done")}</span> : t("Skipped")}</small>}</span>
          </Link></li>;
        })}</ol>
      </nav>
      {!guide.finished && <button type="button" className="secondary-button setup-leave"
        onClick={() => navigate(ADMIN_OPERATIONS_ROUTE, { state: { fromSetup: true } })}>{t("Finish later")}</button>}
    </aside>
    <main className="main-column" id="setup-content" tabIndex={-1}>
      <div className="page-wrap"><section className="page-section setup-step" aria-labelledby="setup-step-title">
        <header className="page-section__header"><div>
          <h1 id="setup-step-title" ref={heading} tabIndex={-1}>{view === "done" ? t("Your server is ready") : t(STEP_TEXT[step].title)}</h1>
          <p>{view === "done" ? t("You can change any of this later in the server settings.") : t(STEP_TEXT[step].intro)}</p>
        </div></header>
        {view === "done" ? <Summary results={results} /> : content[step]()}
        {progress.error && <div className="error-card" role="alert">{progress.error}</div>}
      </section></div>
    </main>
  </div>;
}

function NameStep({ name, actions, onNext }: {
  name: string; onNext: () => Promise<void>;
  actions: (label: string, onNext: () => void, busy: boolean) => ReactNode;
}) {
  const { run, busy, error } = useAdminMutation();
  const [draft, setDraft] = useState(name);
  const submit = async () => {
    const wanted = draft.trim();
    if (wanted && wanted !== name && !await run("mutation SetServerName($name: String!) { setServerName(name: $name) }", { name: wanted }, ["operations", "audit"])) return;
    await onNext();
  };
  return <form className="setup-form" onSubmit={event => { event.preventDefault(); void submit(); }}>
    <Panel title={t("Server name")}><div className="stack">
      <label>{t("Name")}<input maxLength={64} disabled={busy} value={draft} placeholder={name} onChange={event => setDraft(event.target.value)} /></label>
      <p className="field-help">{t("People see this name when they choose a server in their apps.")}</p>
      {error && <div className="error-card" role="alert">{error}</div>}
    </div></Panel>
    {actions(busy ? t("Saving…") : t("Continue"), () => void submit(), busy)}
  </form>;
}

function LibrariesStep({ auth, libraries }: { auth: AuthSnapshot; libraries: Library[] }) {
  const { invalidate } = useInvalidation();
  const [adding, setAdding] = useState(false);
  return <>
    <MediaToolsNotice />
    <Panel title={t("Your libraries")}>
      {libraries.length === 0
        ? <p className="muted-copy">{t("Make one library for each kind of thing: one for films, one for shows, one for music.")}</p>
        : <ul className="settings-list" aria-label={t("Libraries")}>{libraries.map(({ root, ingestCounts }) => <li key={root.id}>
          <span><strong>{root.name}</strong><small>{[libraryKindLabel(root.collectionType), root.path].filter(text => text !== root.name).join(" · ")}</small></span>
          <span role="status">{ingestCounts.total > 0 ? plural(ingestCounts.total, "{count} file found", "{count} files found") : t("No files found yet")}</span>
        </li>)}</ul>}
      <button type="button" className={libraries.length ? "secondary-button" : "primary-button"} onClick={() => setAdding(true)}>{libraries.length ? t("Add another library") : t("Add a library")}</button>
      {libraries.length > 0 && <p className="field-help">{t("VOLT keeps looking through these folders while you carry on.")}</p>}
    </Panel>
    {adding && <AddLibraryDialog accessToken={auth.access_token} takenNames={libraries.map(({ root }) => root.name)}
      onClose={() => setAdding(false)} onAdd={async draft => {
        await createManagedLibrary(auth.access_token, draft);
        invalidate(["library", "jobs", "audit"]);
      }} />}
  </>;
}

function PeopleStep({ people, ownId }: { people: Overview["users"]; ownId?: string }) {
  const [adding, setAdding] = useState(false);
  return <>
    <Panel title={t("Who can watch")}>
      <ul className="settings-list" aria-label={t("People")}>{people.map(person => <li key={person.id}>
        <span><strong>{person.displayName}</strong><small>{person.username}</small></span>
        {person.id === ownId ? <StatusChip tone="accent">{t("You")}</StatusChip> : person.role === "ADMIN" ? <StatusChip>{t("Admin")}</StatusChip> : null}
      </li>)}</ul>
      <div className="row-actions">
        <InviteButton primary />
        <button type="button" className="secondary-button" onClick={() => setAdding(true)}>{t("Add someone yourself")}</button>
      </div>
      <p className="field-help">{t("With a link, people choose their own username and password, and their device is approved for them.")}</p>
    </Panel>
    <UserInvitesPanel />
    {adding && <AddPersonDialog onAdded={() => {}} onClose={() => setAdding(false)} />}
  </>;
}

function AddressCode({ url }: { url: string }) {
  const svg = useMemo(() => {
    const code = qrcode(0, "M");
    code.addData(url);
    code.make();
    return code.createSvgTag({ cellSize: 6, margin: 2, scalable: true });
  }, [url]);
  return <div className="authenticator-qr" role="img" aria-label={t("QR code that opens VOLT on a phone")} dangerouslySetInnerHTML={{ __html: svg }} />;
}

function DevicesStep({ homeNetworkHost, awayUrl, waiting, connected }: {
  homeNetworkHost: string | null; awayUrl: string | null; waiting: Client[]; connected: Client[];
}) {
  const { run, busy, error } = useAdminMutation();
  const [address, setAddress] = useState(() => startingShareAddress(homeNetworkHost));
  const problem = shareAddressProblem(address);
  const origin = problem ? null : shareAddressOrigin(address);
  return <>
    {waiting.length > 0 && <Panel title={t("Waiting for you to approve")}>
      <ul className="settings-list" aria-label={t("Waiting devices")}>{waiting.map(client => <li key={client.id}>
        <span><strong>{client.name}</strong><small>{[deviceKind(client), client.pairingCode && t("Code {code}", { code: client.pairingCode })].filter(Boolean).join(" · ")}</small></span>
        <button type="button" className="primary-button" disabled={busy} aria-label={t("Approve {name}", { name: client.name })}
          onClick={() => void run("mutation ApproveClient($id: ID) { approveClient(id: $id) { id state } }", { id: client.id }, ["identity", "audit"])}>{t("Approve")}</button>
      </li>)}</ul>
      <p className="field-help">{t("Check that the code matches the one on the device.")}</p>
      {error && <div className="error-card" role="alert">{error}</div>}
    </Panel>}
    <Panel title={t("On the TV or phone")}>
      <div className="setup-connect">
        <ol className="remote-steps">
          <li>{t("Connect it to the same home network as this server.")}</li>
          {origin ? <li>{rich("On a phone or tablet, scan the code or open {page}. In a VOLT app, enter {address}.", { page: <strong>{origin}/player/</strong>, address: <strong>{origin}</strong> })}</li>
            : <li>{t("Enter this server’s address below to see what to open on the device.")}</li>}
          <li>{rich("It appears here with a code. Select <b>Approve</b>, then sign in on it.", { b: text => <strong>{text}</strong> })}</li>
          <li>{t("To sign in on a TV, scan the code on its screen with a phone that is already signed in.")}</li>
        </ol>
        {origin && <AddressCode url={`${origin}/player/`} />}
      </div>
      <div className="stack"><label>{t("This server’s address at home")}
        <input value={address} inputMode="url" autoCapitalize="none" spellCheck={false} placeholder="http://192.168.1.10:7070"
          onChange={event => { setAddress(event.target.value); if (!shareAddressProblem(event.target.value)) rememberShareAddress(event.target.value); }} /></label></div>
      <p className="field-help">{problem ?? t("If it doesn’t open on the device, check that this computer’s firewall lets VOLT through.")}</p>
      {awayUrl && <p className="field-help">{rich("Away from home, use {address}.", { address: <strong>{awayUrl}</strong> })}</p>}
    </Panel>
    {connected.length > 0 && <Panel title={t("Connected")}>
      <ul className="settings-list" aria-label={t("Connected devices")}>{connected.map(client => <li key={client.id}>
        <span><strong>{client.name}</strong><small>{deviceKind(client)}</small></span><StatusChip tone="good">{t("Approved")}</StatusChip>
      </li>)}</ul>
    </Panel>}
  </>;
}

function Summary({ results }: { results: Record<SetupStepId, string | null> }) {
  return <>
    <Panel title={t("What you set up")}>
      <ul className="settings-list" aria-label={t("Setup steps")}>{SETUP_STEPS.map(step => <li key={step}>
        <span><strong>{t(STEP_TEXT[step].menu)}</strong><small>{results[step] ?? t("Not done yet")}</small></span>
        <Link className="text-button setup-change" to={`${ADMIN_SETUP_ROUTE}?step=${step}`} aria-label={results[step] ? t("Change: {step}", { step: t(STEP_TEXT[step].menu) }) : t("Do this now: {step}", { step: t(STEP_TEXT[step].menu) })}>{results[step] ? t("Change") : t("Do this now")}</Link>
      </li>)}</ul>
      <p className="field-help">{t("To come back here, open General in the server settings and select Setup guide.")}</p>
    </Panel>
    <div className="setup-actions">
      <Link className="secondary-button" to={ADMIN_OPERATIONS_ROUTE} state={{ fromSetup: true }}>{t("Open the dashboard")}</Link>
      <a className="primary-button" href="/player/">{t("Start watching")}</a>
    </div>
  </>;
}
