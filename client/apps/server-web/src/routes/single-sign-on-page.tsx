import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useQuery } from "urql";
import { SINGLE_SIGN_ON_ROUTE } from "@volt/web-foundation";
import { PasswordField } from "@volt/web-ui";

import { useAdminMutation } from "../admin-mutation";
import { ConfirmDialog } from "../dialog";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, KeyValueList, PageSection, Panel, StatusChip } from "../ui";
import { LibraryAccessFields, useLibraryChoices, type LibraryAccess } from "./library-access-fields";
import { OwnerOnly } from "./owner-only";
import "./connections.css";

export const ADMIN_SINGLE_SIGN_ON_ROUTE = "/admin/single-sign-on";

type NewPeople = "NOBODY" | "LISTED" | "ANYONE";
export type SingleSignOnSettings = {
  enabled: boolean; name: string; issuer: string; clientId: string; hasClientSecret: boolean; allowHomeNetwork: boolean;
  addresses: string[]; newPeople: NewPeople; allowedEmails: string[]; allLibraries: boolean; libraryIds: string[];
  connectedAccounts: number; accountsWithoutPassword: number;
};

const SETTINGS = `query SingleSignOnSettings { singleSignOnSettings {
  enabled name issuer clientId hasClientSecret allowHomeNetwork addresses newPeople allowedEmails allLibraries libraryIds
  connectedAccounts accountsWithoutPassword
} }`;
const SAVE = "mutation SetSingleSignOn($input: SingleSignOnInput!) { setSingleSignOn(input: $input) }";
const REMOVE = "mutation RemoveSingleSignOn { removeSingleSignOn }";

const GOOGLE = "https://accounts.google.com";

type Service = { id: string; label: string; name: string; example: string; steps: ReactNode[]; issuerHelp: string };

const SERVICES: Service[] = [
  { id: "authentik", label: "Authentik", name: "Authentik", example: "https://auth.example.com/application/o/volt/",
    issuerHelp: "On the provider’s page in Authentik it is called OpenID Configuration Issuer.",
    steps: [
      <>In Authentik’s admin area, open Applications and create a new application for VOLT.</>,
      <>Choose OAuth2/OpenID as the provider type, and Confidential as the client type.</>,
      <>Add each address below as a redirect URI, matched strictly.</>,
      <>Finish, then open the new provider to find the values for step 3.</>,
    ] },
  { id: "keycloak", label: "Keycloak", name: "Keycloak", example: "https://auth.example.com/realms/home",
    issuerHelp: "The address of Keycloak, then /realms/ and the name of your realm.",
    steps: [
      <>In Keycloak’s admin console, pick your realm, open Clients and create an OpenID Connect client.</>,
      <>Turn on Client authentication and leave Standard flow on.</>,
      <>Add each address below under Valid redirect URIs.</>,
      <>Save. The secret is on the client’s Credentials tab.</>,
    ] },
  { id: "google", label: "Google", name: "Google", example: GOOGLE,
    issuerHelp: "It is the same for everybody.",
    steps: [
      <>Open <a href="https://console.cloud.google.com/auth/clients" target="_blank" rel="noreferrer">Google Auth Platform</a>, pick or create a project, and create a client of the type Web application.</>,
      <>Add each address below under Authorized redirect URIs. Google only accepts https addresses with a real domain name, so a home network address won’t work.</>,
      <>Copy the client secret straight away, because Google shows it only once. Changes can take a few minutes to work.</>,
    ] },
  { id: "other", label: "Another service", name: "", example: "https://login.example.com",
    issuerHelp: "The service calls it issuer. Its details are at this address, followed by /.well-known/openid-configuration.",
    steps: [
      <>Any service that supports OpenID Connect works, such as Authelia, Pocket ID, Zitadel or Microsoft Entra ID.</>,
      <>Create a web application there that uses the authorization code flow.</>,
      <>Add each address below as a redirect address.</>,
    ] },
];

function serviceOf(settings: SingleSignOnSettings): Service {
  const id = settings.issuer.startsWith(GOOGLE) ? "google" : settings.issuer.includes("/application/o/") ? "authentik"
    : settings.issuer.includes("/realms/") ? "keycloak" : "other";
  return SERVICES.find(service => service.id === id)!;
}

const lines = (value: string) => value.split(/[\s,;]+/).filter(Boolean);

function originOf(address: string): string | null {
  try {
    const { protocol, origin } = new URL(address);
    return /^https?:$/.test(protocol) ? origin : null;
  } catch {
    return null;
  }
}

export function SingleSignOnPage() {
  return <PageSection title="Single sign-on" description="People can sign in with an account they already have at Authentik, Keycloak, Google or a similar service. This is optional, and VOLT passwords keep working.">
    <OwnerOnly reason="Single sign-on decides who can get into this server, so only its owner sets it up."><Setup /></OwnerOnly>
  </PageSection>;
}

function Setup() {
  const [result, reload] = useQuery<{ singleSignOnSettings: SingleSignOnSettings | null }>({ query: SETTINGS, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const [version, setVersion] = useState(0);
  const top = useRef<HTMLDivElement>(null);
  if (!result.data) {
    return result.error ? <EmptyCatalogState title="Single sign-on settings couldn’t be loaded" body="Check the connection to the server and reload this page." /> : <AdminSkeleton label="Loading single sign-on settings…" />;
  }
  const settings = result.data.singleSignOnSettings;
  const changed = () => {
    setVersion(version + 1);
    reload({ requestPolicy: "network-only" });
    // The outcome and what to do next are above the long form.
    top.current?.scrollIntoView?.({ block: "start" });
    top.current?.focus({ preventScroll: true });
  };
  return <div className="connections" ref={top} tabIndex={-1} role="region" aria-label="Single sign-on setup">
    <Status settings={settings} onChanged={changed} />
    <SetupForm key={`${version}-${settings?.enabled}`} settings={settings} onSaved={changed} />
  </div>;
}

function Status({ settings, onChanged }: { settings: SingleSignOnSettings | null; onChanged: () => void }) {
  const change = useAdminMutation();
  const [asking, setAsking] = useState<"off" | "remove" | null>(null);
  if (!settings) {
    return <Panel title="Status"><div className="connection-heading"><StatusChip tone="neutral">Not set up</StatusChip><span>Everybody signs in with a VOLT password. Follow the steps below to add another way.</span></div></Panel>;
  }
  const { name, connectedAccounts, accountsWithoutPassword } = settings;
  const confirm = async () => {
    const { hasClientSecret, connectedAccounts: _, accountsWithoutPassword: __, ...input } = settings;
    const done = asking === "off"
      ? await change.run(SAVE, { input: { ...input, enabled: false } }, ["audit"])
      : await change.run(REMOVE, {}, ["identity", "audit"]);
    if (done) {
      setAsking(null);
      onChanged();
    }
  };
  const ask = (what: "off" | "remove") => { change.setError(null); setAsking(what); };
  return <Panel title="Status">
    <div className="connection-heading"><StatusChip tone={settings.enabled ? "good" : "neutral"}>{settings.enabled ? "On" : "Off"}</StatusChip>
      <span>{settings.enabled ? `The sign-in page has a “Sign in with ${name}” button.` : `Nobody can sign in with ${name} right now. Their connections are kept.`}</span></div>
    <KeyValueList items={[{ label: "People connected", value: connectedAccounts }, { label: "Of those, without a VOLT password", value: accountsWithoutPassword }]} />
    {settings.enabled && connectedAccounts === 0 && <div className="attention-note">
      <p><strong>Try it yourself.</strong> Connect your own account in the player, under Settings and then Account. That proves everything works.</p>
      <a className="secondary-button" href="/player/settings#account">Open player settings</a>
    </div>}
    <div className="connection-actions">
      {settings.enabled && <button type="button" className="secondary-button" onClick={() => ask("off")}>Turn off</button>}
      <button type="button" className="secondary-button secondary-button--danger" onClick={() => ask("remove")}>Remove</button>
    </div>
    {asking && <ConfirmDialog title={asking === "off" ? `Turn off ${name}?` : `Remove ${name}?`} confirmLabel={asking === "off" ? "Turn off" : "Remove"} busyLabel="Saving…"
      busy={change.busy} error={change.error} onClose={() => setAsking(null)} onConfirm={() => void confirm()}
      body={<>
        <p>{asking === "off" ? "People stay signed in where they are, and VOLT passwords keep working." : "VOLT forgets these settings and who was connected. Accounts, watch history and VOLT passwords stay."}</p>
        {accountsWithoutPassword > 0 && <p>{accountsWithoutPassword === 1 ? "1 person has" : `${accountsWithoutPassword} people have`} no VOLT password and can’t sign in again without one. Make them a password reset link on the Users page.</p>}
      </>} />}
  </Panel>;
}

function SetupForm({ settings, onSaved }: { settings: SingleSignOnSettings | null; onSaved: () => void }) {
  const { run, busy, error, setError } = useAdminMutation();
  const { libraries, error: librariesError } = useLibraryChoices();
  const [service, setService] = useState<Service>(() => settings ? serviceOf(settings) : SERVICES[0]!);
  const [name, setName] = useState(settings?.name ?? service.name);
  const [issuer, setIssuer] = useState(settings?.issuer ?? "");
  const [clientId, setClientId] = useState(settings?.clientId ?? "");
  const [secret, setSecret] = useState("");
  const [atHome, setAtHome] = useState(settings?.allowHomeNetwork ?? false);
  const [addresses, setAddresses] = useState(() => (settings?.addresses ?? [window.location.origin]).join("\n"));
  const [newPeople, setNewPeople] = useState<NewPeople>(settings?.newPeople ?? "NOBODY");
  const [emails, setEmails] = useState(settings?.allowedEmails.join("\n") ?? "");
  const [access, setAccess] = useState<LibraryAccess>({ allLibraries: settings?.allLibraries ?? true, libraryIds: settings?.libraryIds ?? [] });

  const google = service.id === "google";
  const origins = [...new Set(lines(addresses).map(originOf).filter(origin => origin !== null))];
  const moved = settings !== null && settings.connectedAccounts > 0 && issuer.trim().replace(/\/+$/, "") !== settings.issuer.replace(/\/+$/, "");

  function choose(next: Service) {
    setError(null);
    if (name === service.name) setName(next.name);
    if (next.id === "google") {
      setIssuer(GOOGLE);
      setAtHome(false);
      if (newPeople === "ANYONE") setNewPeople("NOBODY");
    } else if (google) setIssuer("");
    setService(next);
  }
  async function submit(event: FormEvent) {
    event.preventDefault();
    const known = libraries?.map(library => library.id);
    const input = {
      enabled: true, name: name.trim(), issuer: issuer.trim(), clientId: clientId.trim(), ...(secret ? { clientSecret: secret } : {}),
      allowHomeNetwork: atHome, addresses: lines(addresses), newPeople, allowedEmails: lines(emails), allLibraries: access.allLibraries,
      // The server refuses ticks for libraries that were deleted meanwhile.
      libraryIds: access.allLibraries ? [] : access.libraryIds.filter(id => !known || known.includes(id)),
    };
    if (await run(SAVE, { input }, ["audit"])) onSaved();
  }

  return <form className="connections" onSubmit={event => void submit(event)} onChange={() => { if (error) setError(null); }}>
    <Panel title="1. Choose the service"><fieldset className="dialog-fields" disabled={busy}>
      <div className="connection-choices connection-choices--wrap" role="radiogroup" aria-label="Service">{SERVICES.map(option =>
        <label key={option.id} data-selected={option === service}><input type="radio" name="service" checked={option === service} onChange={() => choose(option)} />{option.label}</label>)}</div>
      <label>Name on the sign-in button<input required maxLength={40} value={name} placeholder="Family login" onChange={event => setName(event.target.value)} /></label>
    </fieldset></Panel>
    <Panel title={`2. Tell ${name.trim() || "the service"} about VOLT`}>
      <ol className="connection-steps">{service.steps.map((step, index) => <li key={index}>{step}</li>)}</ol>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>Addresses people open VOLT at<textarea required rows={2} value={addresses} spellCheck={false} autoCapitalize="none" placeholder="https://volt.example.com" onChange={event => setAddresses(event.target.value)} />
          <small>One per line. The button works at these addresses only.</small></label>
        {origins.map(origin => <CopyField key={origin} label="Redirect address" value={`${origin}${SINGLE_SIGN_ON_ROUTE}`} />)}
        {origins.some(origin => /\/\/(?:localhost|127\.|\[::1\])/.test(origin)) && <p className="permission-note">An address with localhost only works on this computer. Add the one other people use.</p>}
      </fieldset>
    </Panel>
    <Panel title={`3. Tell VOLT about ${name.trim() || "the service"}`}><fieldset className="dialog-fields" disabled={busy}>
      <label>Issuer address<input required type="url" value={issuer} readOnly={google} placeholder={service.example} autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={event => setIssuer(event.target.value)} />
        <small>{service.issuerHelp}</small></label>
      {moved && <p className="permission-note">With another issuer, everybody who is connected now has to connect again.</p>}
      {!google && <label className="connection-checkbox"><input type="checkbox" checked={atHome} onChange={event => setAtHome(event.target.checked)} />This is a device at home</label>}
      <label>Client ID<input required value={clientId} maxLength={1000} autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={event => setClientId(event.target.value)} /></label>
      <PasswordField label="Client secret" value={secret} maxLength={1000} autoComplete="new-password" placeholder={settings?.hasClientSecret ? "Saved. Leave empty to keep it" : ""} onChange={event => setSecret(event.target.value)}
        hint={<small>{settings?.hasClientSecret ? "VOLT never shows the saved one again." : google ? "Google always gives you one." : "Leave it empty if the service didn’t give you one."}</small>} />
    </fieldset></Panel>
    <Panel title="4. Choose who gets in"><fieldset className="dialog-fields" disabled={busy}>
      <p className="muted-copy">People who already have an account here connect it themselves, in the player under Settings and then Account. PINs, two-step sign-in and away-from-home rules still apply to them.</p>
      <div className="library-access" role="radiogroup" aria-label="People without an account here">
        <strong>People without an account here</strong>
        <Choice checked={newPeople === "NOBODY"} title="Can’t get in" help="You add people yourself, as you do now." onChoose={() => setNewPeople("NOBODY")} />
        <Choice checked={newPeople === "LISTED"} title="Get an account if I list their email address" help="Everybody else is refused." onChoose={() => setNewPeople("LISTED")} />
        {!google && <Choice checked={newPeople === "ANYONE"} title={`Get an account if ${name.trim() || "the service"} lets them in`} help="Choose this only if you decide who has an account there." onChoose={() => setNewPeople("ANYONE")} />}
      </div>
      {newPeople === "LISTED" && <label>Email addresses that may join<textarea required rows={3} value={emails} spellCheck={false} autoCapitalize="none" placeholder={"anna@example.com\nexample.org"} onChange={event => setEmails(event.target.value)} />
        <small>One per line. A domain such as example.org lets in everybody who has an address there.{service.id === "authentik" ? " Authentik has to say that addresses are confirmed, which it doesn’t do by default since version 2025.10." : ""}</small></label>}
      {newPeople !== "NOBODY" && <LibraryAccessFields access={access} libraries={libraries} error={librariesError} onChange={setAccess} />}
    </fieldset></Panel>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="connection-actions"><button type="submit" className="primary-button" disabled={busy}>{busy ? "Checking the service…" : settings?.enabled ? "Check and save" : "Check and turn on"}</button></div>
  </form>;
}

function Choice({ checked, title, help, onChoose }: { checked: boolean; title: string; help: string; onChoose: () => void }) {
  return <label className="choice-row"><input type="radio" name="new-people" checked={checked} onChange={onChoose} /><span><strong>{title}</strong><small>{help}</small></span></label>;
}

function CopyField({ label, value }: { label: string; value: string }) {
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const [copied, setCopied] = useState(false);
  async function copy() {
    field.current?.select();
    try {
      // Browsers only offer the clipboard on secure pages.
      if (navigator.clipboard) await navigator.clipboard.writeText(value);
      else if (!document.execCommand("copy")) return;
      setCopied(true);
    } catch { /* It is selected, so the keyboard shortcut still works. */ }
  }
  return <div className="connection-field"><label htmlFor={id}>{label}</label><div className="connection-copy">
    <input id={id} ref={field} readOnly value={value} onFocus={event => event.target.select()} />
    <button type="button" className="secondary-button" onClick={() => void copy()}>{copied ? "Copied" : "Copy"}</button>
  </div></div>;
}
