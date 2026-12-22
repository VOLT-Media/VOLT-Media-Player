import { rich } from "@volt/web-ui";
import { msg, t } from "@volt/web-foundation";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useQuery } from "urql";

import { useAdminMutation } from "../admin-mutation";
import { ConfirmDialog } from "../dialog";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, KeyValueList, PageSection, Panel, StatusChip, formatTimestamp } from "../ui";
import "./remote-access-page.css";

export const ADMIN_REMOTE_ACCESS_ROUTE = "/admin/remote-access";

type Mode = "off" | "private_network" | "automatic" | "own_certificate" | "proxy";
type Check = {
  id: string; status: "passed" | "failed" | "unsure"; title: string; detail: string; fix: string | null; technical: string | null;
};
export type RemoteAccess = {
  state: "off" | "working" | "ready" | "untested" | "needs_attention";
  mode: Mode;
  url: string | null;
  activity: string | null;
  address: string | null;
  internetAddress: string | null;
  localAddress: string | null;
  localPort: number;
  publicPort: number;
  openRouterPort: boolean;
  routerPortOpen: boolean;
  certificatePath: string | null;
  keyPath: string | null;
  certificateExpiresAtMs: number | null;
  checks: Check[];
  testedAtMs: number | null;
  lastOutsideVisitAtMs: number | null;
};

const OWNER_QUERY = "query RemoteAccessOwner { viewer { isOwner } }";
export const REMOTE_ACCESS_QUERY = "query RemoteAccess { remoteAccess }";
const CONFIGURE = "mutation ConfigureRemoteAccess($input: RemoteAccessInput!) { configureRemoteAccess(input: $input) }";
const TEST = "mutation TestRemoteAccess { testRemoteAccess }";

const CHOICES: Array<{ mode: Mode; title: string; body: string }> = [
  { mode: "off", title: msg("Only at home"), body: msg("Nothing outside your home network can reach VOLT. This is how VOLT starts.") },
  { mode: "private_network", title: msg("Tailscale or another private network"), body: msg("Only devices you add to your private network can connect. Nothing is opened to the internet, but every device needs that network’s app.") },
  { mode: "automatic", title: msg("A secure web address"), body: msg("People type an address and sign in, with nothing to install. VOLT gets a free certificate and keeps it current. One router port has to be open.") },
  { mode: "proxy", title: msg("I use a reverse proxy"), body: msg("Caddy, nginx, Traefik, Cloudflare Tunnel or similar already provides HTTPS and passes visitors on to VOLT.") },
  { mode: "own_certificate", title: msg("I have my own certificate"), body: msg("VOLT serves HTTPS with certificate files you keep on this computer.") },
];

const STATES = {
  off: { tone: "neutral", label: msg("Only at home") },
  working: { tone: "accent", label: msg("Working") },
  ready: { tone: "good", label: msg("Ready") },
  untested: { tone: "warn", label: msg("Not confirmed yet") },
  needs_attention: { tone: "bad", label: msg("Needs attention") },
} as const;

const CHECKS = {
  passed: { tone: "good", label: msg("Works") },
  failed: { tone: "bad", label: msg("Fix this") },
  unsure: { tone: "warn", label: msg("Check this") },
} as const;

export function RemoteAccessPage() {
  return <PageSection title={t("Remote access")} description={t("Watch when you’re away from home. This is optional, and VOLT works at home without it.")}><RemoteAccessContent /></PageSection>;
}

/** The whole page below its heading. The guided setup shows it as one of its steps. */
export function RemoteAccessContent() {
  const [owner] = useQuery<{ viewer: { isOwner: boolean } | null }>({ query: OWNER_QUERY });
  const isOwner = owner.data?.viewer?.isOwner === true;
  const [result, refresh] = useQuery<{ remoteAccess: RemoteAccess }>({
    query: REMOTE_ACCESS_QUERY, pause: !isOwner, requestPolicy: "network-only",
  });
  useHandleGraphqlError(owner.error, result.error);
  const status = result.data?.remoteAccess;
  const working = status?.state === "working";
  useEffect(() => {
    if (!isOwner) return;
    const timer = window.setInterval(() => refresh({ requestPolicy: "network-only" }), working ? 1_500 : 15_000);
    return () => window.clearInterval(timer);
  }, [isOwner, working, refresh]);

  if (owner.data && !isOwner) {
    return <EmptyCatalogState title={t("Only the server owner can change this")} body={t("Remote access decides who can reach this home from the internet, so it isn’t shared with other administrators.")} />;
  }
  if (status) {
    return <RemoteAccessSetup status={status} onChange={() => refresh({ requestPolicy: "network-only" })} />;
  }
  if (owner.error || result.error) {
    return <EmptyCatalogState title={t("Remote access settings couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} />;
  }
  return <AdminSkeleton label={t("Loading remote access…")} />;
}

export function RemoteAccessSetup({ status, onChange }: { status: RemoteAccess; onChange: () => void }) {
  const change = useAdminMutation();
  const [confirming, setConfirming] = useState(false);
  const on = status.mode !== "off";

  async function configure(input: Record<string, unknown>) {
    const saved = await change.run(CONFIGURE, { input }, []);
    if (saved) onChange();
    return saved !== null;
  }

  return <div className="remote-access">
    {on && <StatusPanel status={status} busy={change.busy}
      onTest={async () => { if (await change.run(TEST, {}, [])) onChange(); }}
      onTurnOff={() => { change.setError(null); setConfirming(true); }} />}
    {on && <PortForward status={status} />}
    <SetupForm key={status.mode} status={status} busy={change.busy} onSave={configure} onTurnOff={() => { change.setError(null); setConfirming(true); }} />
    {change.error && !confirming && <div className="error-card" role="alert">{change.error}</div>}
    {confirming && <ConfirmDialog title={t("Turn off remote access?")} confirmLabel={t("Turn off")} busyLabel={t("Turning off…")}
      body={<p>{t("People away from home won’t be able to connect until you turn it on again. Watching at home isn’t affected.")}</p>}
      busy={change.busy} error={change.error} onClose={() => setConfirming(false)}
      onConfirm={async () => { if (await configure({ mode: "OFF" })) setConfirming(false); }} />}
  </div>;
}

function StatusPanel({ status, busy, onTest, onTurnOff }: { status: RemoteAccess; busy: boolean; onTest: () => void; onTurnOff: () => void }) {
  const state = STATES[status.state];
  const working = status.state === "working";
  const secure = status.mode === "automatic" || status.mode === "own_certificate";
  return <Panel title={t("Status")}>
    <div className="remote-status">
      <div className="remote-status-line" role="status" aria-live="polite">
        <StatusChip tone={state.tone}>{t(state.label)}</StatusChip>
        {working && <span>{status.activity}…</span>}
        {status.state === "untested" && <span>{t("Open the address on a phone with Wi-Fi turned off. This page shows when the visit arrives.")}</span>}
      </div>
      {status.url && <AddressField url={status.url} />}
      <KeyValueList items={[
        { label: t("Last visit from away"), value: status.lastOutsideVisitAtMs ? formatTimestamp(status.lastOutsideVisitAtMs) : t("None since the server started") },
        ...(secure && status.certificateExpiresAtMs ? [{ label: t("Certificate valid until"), value: formatTimestamp(status.certificateExpiresAtMs) }] : []),
        ...(status.testedAtMs ? [{ label: t("Last tested"), value: formatTimestamp(status.testedAtMs) }] : []),
      ]} />
      {!working && status.checks.length > 0 && <ul className="remote-checks" aria-label={t("Test results")}>
        {status.checks.map(check => <li key={check.id} data-status={check.status}>
          <StatusChip tone={CHECKS[check.status].tone}>{t(CHECKS[check.status].label)}</StatusChip>
          <div>
            <h4>{check.title}</h4>
            <p>{check.detail}</p>
            {check.fix && <p className="remote-fix"><strong>{t("What to do:")}</strong> {check.fix}</p>}
            {check.technical && <details><summary>{t("Technical detail")}</summary><code>{check.technical}</code></details>}
          </div>
        </li>)}
      </ul>}
      <div className="remote-actions">
        <button type="button" className="primary-button" disabled={busy || working} onClick={onTest}>{working ? t("Working…") : t("Test now")}</button>
        <button type="button" className="secondary-button" disabled={busy} onClick={onTurnOff}>{t("Turn off")}</button>
      </div>
    </div>
  </Panel>;
}

function AddressField({ url }: { url: string }) {
  const field = useRef<HTMLInputElement>(null);
  const [copied, setCopied] = useState(false);
  async function copy() {
    field.current?.select();
    try {
      // Browsers only offer the clipboard on secure pages, and this page is often
      // opened over the home network.
      if (navigator.clipboard) await navigator.clipboard.writeText(url);
      else if (!document.execCommand("copy")) return;
      setCopied(true);
    } catch { /* The address is selected, so the keyboard shortcut still works. */ }
  }
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 2_000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return <div className="remote-address">
    <label htmlFor="remote-address">{t("Address to enter in the VOLT apps or a browser")}</label>
    <div><input id="remote-address" ref={field} readOnly value={url} onFocus={event => event.target.select()} />
      <button type="button" className="secondary-button" onClick={() => void copy()}>{copied ? t("Copied") : t("Copy")}</button></div>
  </div>;
}

function PortForward({ status }: { status: RemoteAccess }) {
  const secure = status.mode === "automatic" || status.mode === "own_certificate";
  if (!secure || status.routerPortOpen || status.state === "working") return null;
  return <Panel title={t("Port forward for your router")}>
    <p className="muted-copy">{t("If your router didn’t open the port by itself, add this in its settings. It’s often called “port forwarding” or “virtual server”.")}</p>
    <KeyValueList items={[
      { label: t("Protocol"), value: "TCP" },
      { label: t("Outside port"), value: status.publicPort },
      { label: t("Send to device"), value: status.localAddress ?? t("This computer’s address on your home network") },
      { label: t("Inside port"), value: status.localPort },
    ]} />
    <p className="field-help">{t("Forward only this port. VOLT’s usual port isn’t encrypted and should stay inside your home.")}</p>
  </Panel>;
}

function SetupForm({ status, busy, onSave, onTurnOff }: {
  status: RemoteAccess; busy: boolean; onSave: (input: Record<string, unknown>) => Promise<boolean>; onTurnOff: () => void;
}) {
  const [mode, setMode] = useState<Mode>(status.mode);
  const [address, setAddress] = useState(status.address ?? "");
  const [localPort, setLocalPort] = useState(String(status.localPort));
  const [publicPort, setPublicPort] = useState(String(status.publicPort));
  const [openRouterPort, setOpenRouterPort] = useState(status.openRouterPort);
  const [certificatePath, setCertificatePath] = useState(status.certificatePath ?? "");
  const [keyPath, setKeyPath] = useState(status.keyPath ?? "");
  const secure = mode === "automatic" || mode === "own_certificate";

  function choose(next: Mode) {
    setMode(next);
    // An address for one way in is rarely right for another.
    setAddress(next === status.mode ? status.address ?? "" : "");
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    if (mode === "off") {
      if (status.mode !== "off") onTurnOff();
      return;
    }
    void onSave({
      mode: mode.toUpperCase(),
      address: address.trim() || null,
      openRouterPort,
      ...(secure ? { localPort: Number(localPort) } : {}),
      ...(mode === "own_certificate" || mode === "proxy" ? { publicPort: Number(publicPort) } : {}),
      ...(mode === "own_certificate" ? { certificatePath, keyPath } : {}),
    });
  }

  return <Panel title={t("How people reach VOLT away from home")}>
    <form onSubmit={submit}>
      <fieldset className="dialog-fields" disabled={busy}>
        <legend className="sr-only">{t("Choose one")}</legend>
        <div className="remote-choices">
          {CHOICES.map(choice => <label key={choice.mode} className="remote-choice" data-selected={mode === choice.mode}>
            <input type="radio" name="remote-access-mode" value={choice.mode} checked={mode === choice.mode} onChange={() => choose(choice.mode)} />
            <span><strong>{t(choice.title)}</strong><small>{t(choice.body)}</small></span>
          </label>)}
        </div>

        {mode === "private_network" && <>
          <ol className="remote-steps">
            <li>{rich("Install <link>Tailscale</link> on this computer and sign in.", { link: text => <a href="https://tailscale.com/download" target="_blank" rel="noreferrer">{text}</a> })}</li>
            <li>{t("Install it on each phone, laptop or TV that should connect, and sign in to the same account.")}</li>
            <li>{t("Turn this on. VOLT finds its address and shows it here.")}</li>
          </ol>
          <label>{t("Address on another private network (optional)")}
            <input value={address} onChange={event => setAddress(event.target.value)} placeholder="10.8.0.1" autoCapitalize="none" spellCheck={false} aria-describedby="remote-private-help" /></label>
          <p className="field-help" id="remote-private-help">{t("Leave this empty for Tailscale. For WireGuard, ZeroTier or similar, enter this computer’s address on that network.")}</p>
        </>}

        {mode === "automatic" && <>
          <label>{t("Your own domain (optional)")}
            <input value={address} onChange={event => setAddress(event.target.value)} placeholder="media.example.com" autoCapitalize="none" spellCheck={false} aria-describedby="remote-domain-help" /></label>
          <p className="field-help" id="remote-domain-help">{t("Leave this empty to use your home’s internet address. Internet providers can change that address, and then people need the new one from this page. A domain, or a dynamic DNS name, stays the same.")}</p>
        </>}

        {mode === "own_certificate" && <>
          <label>{t("Web address")}<input required value={address} onChange={event => setAddress(event.target.value)} placeholder="media.example.com" autoCapitalize="none" spellCheck={false} /></label>
          <label>{t("Certificate file on this server")}<input required value={certificatePath} onChange={event => setCertificatePath(event.target.value)} placeholder="C:\certificates\fullchain.pem" autoCapitalize="none" spellCheck={false} aria-describedby="remote-certificate-help" /></label>
          <p className="field-help" id="remote-certificate-help">{t("A PEM file with the whole chain, usually called fullchain.pem. VOLT picks up renewed files by itself.")}</p>
          <label>{t("Private key file on this server")}<input required value={keyPath} onChange={event => setKeyPath(event.target.value)} placeholder="C:\certificates\privkey.pem" autoCapitalize="none" spellCheck={false} /></label>
        </>}

        {mode === "proxy" && <>
          <label>{t("Web address")}<input required value={address} onChange={event => setAddress(event.target.value)} placeholder="media.example.com" autoCapitalize="none" spellCheck={false} aria-describedby="remote-proxy-help" /></label>
          <p className="field-help" id="remote-proxy-help">{t("Send this address to VOLT’s usual port. The proxy needs to pass on the X-Forwarded-For and X-Forwarded-Proto headers and allow WebSockets. The test checks all three.")}</p>
        </>}

        {secure && <label className="remote-checkbox">
          <input type="checkbox" checked={openRouterPort} onChange={event => setOpenRouterPort(event.target.checked)} />
          <span>{t("Ask my router to open the port (UPnP)")}</span>
        </label>}

        {(secure || mode === "proxy") && <details className="remote-advanced"><summary>{t("Advanced")}</summary>
          <div>
            {secure && <label>{t("Port on this computer")}<input type="number" required min={1} max={65535} value={localPort} onChange={event => setLocalPort(event.target.value)} /></label>}
            {mode !== "automatic" && <label>{t("Port people connect to")}<input type="number" required min={1} max={65535} value={publicPort} onChange={event => setPublicPort(event.target.value)} /></label>}
          </div>
          {mode === "automatic" && <p className="field-help">{t("People connect on port 443, because that’s where the certificate service checks.")}</p>}
        </details>}

        {mode === "automatic" && <p className="remote-terms">{rich("The certificate comes from Let’s Encrypt, a free non-profit service. Turning this on accepts its <link>subscriber agreement</link>. The address appears in public certificate records, as for every website. If your router can’t say what your internet address is, VOLT asks Cloudflare.", { link: text => <a href="https://letsencrypt.org/repository/" target="_blank" rel="noreferrer">{text}</a> })}</p>}

        {(mode !== "off" || status.mode !== "off") && <div className="remote-actions">
          <button type="submit" className="primary-button">{busy ? t("Saving…") : mode === "off" ? t("Turn off remote access") : mode === status.mode ? t("Save changes") : status.mode === "off" ? t("Turn on") : t("Switch to this")}</button>
        </div>}
      </fieldset>
    </form>
  </Panel>;
}
