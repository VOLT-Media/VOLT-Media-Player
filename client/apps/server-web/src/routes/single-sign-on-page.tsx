import { useId, useRef, useState, type FormEvent } from "react";
import { useQuery } from "urql";
import { SINGLE_SIGN_ON_ROUTE, msg, plural, t } from "@volt/web-foundation";
import { PasswordField, rich } from "@volt/web-ui";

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

type Service = { id: string; label: string; name: string; example: string; steps: string[]; issuerHelp: string };

const GOOGLE_CLIENTS = "https://console.cloud.google.com/auth/clients";

const SERVICES: Service[] = [
  { id: "authentik", label: "Authentik", name: "Authentik", example: "https://auth.example.com/application/o/volt/",
    issuerHelp: msg("On the provider’s page in Authentik it is called OpenID Configuration Issuer."),
    steps: [
      msg("In Authentik’s admin area, open Applications and create a new application for VOLT."),
      msg("Choose OAuth2/OpenID as the provider type, and Confidential as the client type."),
      msg("Add each address below as a redirect URI, matched strictly."),
      msg("Finish, then open the new provider to find the values for step 3."),
    ] },
  { id: "keycloak", label: "Keycloak", name: "Keycloak", example: "https://auth.example.com/realms/home",
    issuerHelp: msg("The address of Keycloak, then /realms/ and the name of your realm."),
    steps: [
      msg("In Keycloak’s admin console, pick your realm, open Clients and create an OpenID Connect client."),
      msg("Turn on Client authentication and leave Standard flow on."),
      msg("Add each address below under Valid redirect URIs."),
      msg("Save. The secret is on the client’s Credentials tab."),
    ] },
  { id: "google", label: "Google", name: "Google", example: GOOGLE,
    issuerHelp: msg("It is the same for everybody."),
    steps: [
      msg("Open <link>Google Auth Platform</link>, pick or create a project, and create a client of the type Web application."),
      msg("Add each address below under Authorized redirect URIs. Google only accepts https addresses with a real domain name, so a home network address won’t work."),
      msg("Copy the client secret straight away, because Google shows it only once. Changes can take a few minutes to work."),
    ] },
  { id: "other", label: msg("Another service"), name: "", example: "https://login.example.com",
    issuerHelp: msg("The service calls it issuer. Its details are at this address, followed by /.well-known/openid-configuration."),
    steps: [
      msg("Any service that supports OpenID Connect works, such as Authelia, Pocket ID, Zitadel or Microsoft Entra ID."),
      msg("Create a web application there that uses the authorization code flow."),
      msg("Add each address below as a redirect address."),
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
  return <PageSection title={t("Single sign-on")} description={t("People can sign in with an account they already have at Authentik, Keycloak, Google or a similar service. This is optional, and VOLT passwords keep working.")}>
    <OwnerOnly reason={t("Single sign-on decides who can get into this server, so only its owner sets it up.")}><Setup /></OwnerOnly>
  </PageSection>;
}

function Setup() {
  const [result, reload] = useQuery<{ singleSignOnSettings: SingleSignOnSettings | null }>({ query: SETTINGS, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const [version, setVersion] = useState(0);
  const top = useRef<HTMLDivElement>(null);
  if (!result.data) {
    return result.error ? <EmptyCatalogState title={t("Single sign-on settings couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} /> : <AdminSkeleton label={t("Loading single sign-on settings…")} />;
  }
  const settings = result.data.singleSignOnSettings;
  const changed = () => {
    setVersion(version + 1);
    reload({ requestPolicy: "network-only" });
    // The outcome and what to do next are above the long form.
    top.current?.scrollIntoView?.({ block: "start" });
    top.current?.focus({ preventScroll: true });
  };
  return <div className="connections" ref={top} tabIndex={-1} role="region" aria-label={t("Single sign-on setup")}>
    <Status settings={settings} onChanged={changed} />
    <SetupForm key={`${version}-${settings?.enabled}`} settings={settings} onSaved={changed} />
  </div>;
}

function Status({ settings, onChanged }: { settings: SingleSignOnSettings | null; onChanged: () => void }) {
  const change = useAdminMutation();
  const [asking, setAsking] = useState<"off" | "remove" | null>(null);
  if (!settings) {
    return <Panel title={t("Status")}><div className="connection-heading"><StatusChip tone="neutral">{t("Not set up")}</StatusChip><span>{t("Everybody signs in with a VOLT password. Follow the steps below to add another way.")}</span></div></Panel>;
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
  return <Panel title={t("Status")}>
    <div className="connection-heading"><StatusChip tone={settings.enabled ? "good" : "neutral"}>{settings.enabled ? t("On") : t("Off")}</StatusChip>
      <span>{settings.enabled ? t("The sign-in page has a “Sign in with {name}” button.", { name }) : t("Nobody can sign in with {name} right now. Their connections are kept.", { name })}</span></div>
    <KeyValueList items={[{ label: t("People connected"), value: connectedAccounts }, { label: t("Of those, without a VOLT password"), value: accountsWithoutPassword }]} />
    {settings.enabled && connectedAccounts === 0 && <div className="attention-note">
      <p>{rich("<b>Try it yourself.</b> Connect your own account in the player, under Settings and then Account. That proves everything works.", { b: text => <strong>{text}</strong> })}</p>
      <a className="secondary-button" href="/player/settings#account">{t("Open player settings")}</a>
    </div>}
    <div className="connection-actions">
      {settings.enabled && <button type="button" className="secondary-button" onClick={() => ask("off")}>{t("Turn off")}</button>}
      <button type="button" className="secondary-button secondary-button--danger" onClick={() => ask("remove")}>{t("Remove")}</button>
    </div>
    {asking && <ConfirmDialog title={asking === "off" ? t("Turn off {name}?", { name }) : t("Remove {name}?", { name })} confirmLabel={asking === "off" ? t("Turn off") : t("Remove")} busyLabel={t("Saving…")}
      busy={change.busy} error={change.error} onClose={() => setAsking(null)} onConfirm={() => void confirm()}
      body={<>
        <p>{asking === "off" ? t("People stay signed in where they are, and VOLT passwords keep working.") : t("VOLT forgets these settings and who was connected. Accounts, watch history and VOLT passwords stay.")}</p>
        {accountsWithoutPassword > 0 && <p>{plural(accountsWithoutPassword,
          "{count} person has no VOLT password and can’t sign in again without one. Make them a password reset link on the Users page.",
          "{count} people have no VOLT password and can’t sign in again without one. Make them a password reset link on the Users page.")}</p>}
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

  const shownName = name.trim() || t("the service");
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
    <Panel title={t("1. Choose the service")}><fieldset className="dialog-fields" disabled={busy}>
      <div className="connection-choices connection-choices--wrap" role="radiogroup" aria-label={t("Service")}>{SERVICES.map(option =>
        <label key={option.id} data-selected={option === service}><input type="radio" name="service" checked={option === service} onChange={() => choose(option)} />{t(option.label)}</label>)}</div>
      <label>{t("Name on the sign-in button")}<input required maxLength={40} value={name} placeholder={t("Family login")} onChange={event => setName(event.target.value)} /></label>
    </fieldset></Panel>
    <Panel title={t("2. Tell {name} about VOLT", { name: shownName })}>
      <ol className="connection-steps">{service.steps.map(step => <li key={step}>{rich(step, { link: text => <a href={GOOGLE_CLIENTS} target="_blank" rel="noreferrer">{text}</a> })}</li>)}</ol>
      <fieldset className="dialog-fields" disabled={busy}>
        <label>{t("Addresses people open VOLT at")}<textarea required rows={2} value={addresses} spellCheck={false} autoCapitalize="none" placeholder="https://volt.example.com" onChange={event => setAddresses(event.target.value)} />
          <small>{t("One per line. The button works at these addresses only.")}</small></label>
        {origins.map(origin => <CopyField key={origin} label={t("Redirect address")} value={`${origin}${SINGLE_SIGN_ON_ROUTE}`} />)}
        {origins.some(origin => /\/\/(?:localhost|127\.|\[::1\])/.test(origin)) && <p className="permission-note">{t("An address with localhost only works on this computer. Add the one other people use.")}</p>}
      </fieldset>
    </Panel>
    <Panel title={t("3. Tell VOLT about {name}", { name: shownName })}><fieldset className="dialog-fields" disabled={busy}>
      <label>{t("Issuer address")}<input required type="url" value={issuer} readOnly={google} placeholder={service.example} autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={event => setIssuer(event.target.value)} />
        <small>{t(service.issuerHelp)}</small></label>
      {moved && <p className="permission-note">{t("With another issuer, everybody who is connected now has to connect again.")}</p>}
      {!google && <label className="connection-checkbox"><input type="checkbox" checked={atHome} onChange={event => setAtHome(event.target.checked)} />{t("This is a device at home")}</label>}
      <label>{t("Client ID")}<input required value={clientId} maxLength={1000} autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={event => setClientId(event.target.value)} /></label>
      <PasswordField label={t("Client secret")} value={secret} maxLength={1000} autoComplete="new-password" placeholder={settings?.hasClientSecret ? t("Saved. Leave empty to keep it") : ""} onChange={event => setSecret(event.target.value)}
        hint={<small>{settings?.hasClientSecret ? t("VOLT never shows the saved one again.") : google ? t("Google always gives you one.") : t("Leave it empty if the service didn’t give you one.")}</small>} />
    </fieldset></Panel>
    <Panel title={t("4. Choose who gets in")}><fieldset className="dialog-fields" disabled={busy}>
      <p className="muted-copy">{t("People who already have an account here connect it themselves, in the player under Settings and then Account. PINs, two-step sign-in and away-from-home rules still apply to them.")}</p>
      <div className="library-access" role="radiogroup" aria-label={t("People without an account here")}>
        <strong>{t("People without an account here")}</strong>
        <Choice checked={newPeople === "NOBODY"} title={t("Can’t get in")} help={t("You add people yourself, as you do now.")} onChoose={() => setNewPeople("NOBODY")} />
        <Choice checked={newPeople === "LISTED"} title={t("Get an account if I list their email address")} help={t("Everybody else is refused.")} onChoose={() => setNewPeople("LISTED")} />
        {!google && <Choice checked={newPeople === "ANYONE"} title={t("Get an account if {name} lets them in", { name: shownName })} help={t("Choose this only if you decide who has an account there.")} onChoose={() => setNewPeople("ANYONE")} />}
      </div>
      {newPeople === "LISTED" && <label>{t("Email addresses that may join")}<textarea required rows={3} value={emails} spellCheck={false} autoCapitalize="none" placeholder={"anna@example.com\nexample.org"} onChange={event => setEmails(event.target.value)} />
        <small>{t("One per line. A domain such as example.org lets in everybody who has an address there.")}{service.id === "authentik" && <> {t("Authentik has to say that addresses are confirmed, which it doesn’t do by default since version 2025.10.")}</>}</small></label>}
      {newPeople !== "NOBODY" && <LibraryAccessFields access={access} libraries={libraries} error={librariesError} onChange={setAccess} />}
    </fieldset></Panel>
    {error && <div className="error-card" role="alert">{error}</div>}
    <div className="connection-actions"><button type="submit" className="primary-button" disabled={busy}>{busy ? t("Checking the service…") : settings?.enabled ? t("Check and save") : t("Check and turn on")}</button></div>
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
    <button type="button" className="secondary-button" onClick={() => void copy()}>{copied ? t("Copied") : t("Copy")}</button>
  </div></div>;
}
