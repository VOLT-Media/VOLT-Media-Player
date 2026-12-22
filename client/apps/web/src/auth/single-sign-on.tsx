import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import {
  PLAYER_ROOT_ROUTE,
  PLAYER_SIGN_IN_ROUTE,
  SINGLE_SIGN_ON_ROUTE,
  forgetSingleSignOnTrip,
  insideVoltApp,
  readSingleSignOnTrip,
  type AuthSnapshot,
  type SingleSignOnProvider,
} from "@volt/web-foundation";
import { PasswordField, TwoStepHelp, useSingleSignOnTrip } from "@volt/web-ui";

import type { VoltRuntimeLike } from "../runtime/module";
import { accountRequest } from "./account-request";
import { AuthCard } from "./forms";
import { SESSION_HINT_KEY } from "./quick-connect";
import { browserClientDevice, errorMessage, rememberOnThisServer } from "./session";
import { useChange } from "./use-change";

const FINISH = "mutation FinishSingleSignOn($input:FinishSingleSignOnInput!){finishSingleSignOn(input:$input){userId}}";
const MINE = "query MySingleSignOn{mySingleSignOn{provider{name addresses} connectedAs hasPassword}}";
const CONNECT = "mutation ConnectSingleSignOn($currentPassword:String!,$address:String!){startSingleSignOnConnection(currentPassword:$currentPassword,address:$address)}";
const DISCONNECT = "mutation DisconnectSingleSignOn($currentPassword:String!){disconnectMySingleSignOn(currentPassword:$currentPassword)}";

const SETTINGS_ROUTE = "/player/settings";

export const singleSignOnAppHelp = (name: string) => `In a Volt app, choose “Use a code from your phone instead” and sign in with ${name} on that phone.`;

/** What the provider put in the address when it sent this browser back. */
type Return = { state: string; code: string; issuer: string | null } | { refusal: string } | null;

function readReturn(search: string): Return {
  const query = new URLSearchParams(search);
  const refusal = query.get("error");
  if (refusal) return { refusal };
  const state = query.get("state");
  const code = query.get("code");
  return state && code ? { state, code, issuer: query.get("iss") } : null;
}

type Step =
  | { kind: "working" }
  | { kind: "asking"; message: string | null }
  | { kind: "failed"; message: string }
  | { kind: "nothing" };

/** Where the provider sends people back to, and the only page that reads what it says. */
export function SingleSignOnPage({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const navigate = useNavigate();
  const location = useLocation();
  const [answer] = useState(() => readReturn(location.search));
  const [trip] = useState(readSingleSignOnTrip);
  const name = trip?.name ?? "your account";
  const [step, setStep] = useState<Step>(() => !answer ? { kind: "nothing" }
    : "refusal" in answer ? { kind: "failed", message: refusalMessage(answer.refusal, name) } : { kind: "working" });
  const [needsPin, setNeedsPin] = useState(false);
  const [needsCode, setNeedsCode] = useState(false);
  const [pin, setPin] = useState("");
  const [code, setCode] = useState("");
  const started = useRef(false);

  const finish = async (extra: { pin?: string; twoFactorCode?: string }) => {
    if (!answer || "refusal" in answer) return;
    setStep({ kind: "working" });
    let userId: string | null;
    try {
      const data = await accountRequest<{ finishSingleSignOn: { userId: string | null } }>(FINISH, {
        input: { ...answer, device: browserClientDevice(), ...extra },
      }, trip?.connecting === false ? null : auth.access_token);
      userId = data.finishSingleSignOn.userId;
    } catch (caught) {
      const reason = (caught as { code?: string }).code;
      const pinAsked = reason === "PIN_REQUIRED" || reason === "INCORRECT_PIN";
      const codeAsked = reason === "TWO_FACTOR_REQUIRED" || reason === "TWO_FACTOR_INVALID";
      if (!pinAsked && !codeAsked) return setStep({ kind: "failed", message: errorMessage(caught) });
      if (pinAsked) { setNeedsPin(true); setPin(""); } else { setNeedsCode(true); setCode(""); }
      const wrong = reason === "INCORRECT_PIN" || reason === "TWO_FACTOR_INVALID";
      return setStep({ kind: "asking", message: wrong ? errorMessage(caught) : null });
    }
    forgetSingleSignOnTrip();
    if (userId === null) return navigate(trip?.returnTo ?? SETTINGS_ROUTE, { replace: true, state: { singleSignOnConnected: true } });
    try {
      window.localStorage.setItem(SESSION_HINT_KEY, "1");
      await runtime.refreshBrowserSession(userId);
      await rememberOnThisServer(runtime);
    } catch {
      // The session is in this browser's cookies, so a fresh page picks it up.
      return window.location.assign(trip?.returnTo ?? PLAYER_ROOT_ROUTE);
    }
    const next = trip?.returnTo ?? PLAYER_ROOT_ROUTE;
    if (next.startsWith("/admin")) window.location.assign(next);
    else navigate(next, { replace: true });
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    // The code works once, but it has no business in the history or in a screenshot.
    if (location.search) navigate(SINGLE_SIGN_ON_ROUTE, { replace: true });
    void finish({});
  }, []);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void finish({ ...(pin ? { pin } : {}), ...(code ? { twoFactorCode: code.trim() } : {}) });
  };
  const connecting = trip?.connecting === true && auth.is_authenticated;

  return <div className="sign-in-page auth-flow">
    <div className="auth-flow-brand" aria-hidden="true">
      <svg viewBox="0 0 28 42"><path d="M15 1H28L17 17H27L3 41L10 23H1Z" fill="currentColor" /></svg>
      <span>VOLT</span>
    </div>
    {step.kind === "working" ? <AuthCard eyebrow="Volt" title={connecting ? "Connecting your account" : "Signing you in"}><p role="status">Checking with {name}…</p></AuthCard>
      : step.kind === "asking" ? <form className="auth-card" onSubmit={submit} aria-labelledby="auth-flow-title">
        <span className="eyebrow">Volt</span>
        <h1 id="auth-flow-title">One more step</h1>
        <p>{name} knows who you are. Your Volt account also asks for {needsPin && needsCode ? "a PIN and a code" : needsPin ? "a PIN" : "a code"}.</p>
        {needsPin && <label>Account PIN<input autoFocus={!pin} type="password" inputMode="numeric" autoComplete="off" minLength={4} maxLength={6} required value={pin} onChange={event => setPin(event.target.value)} /></label>}
        {needsCode && <label>Authenticator or recovery code<input autoFocus autoComplete="one-time-code" required maxLength={32} value={code} onChange={event => setCode(event.target.value)} /></label>}
        {needsCode && <TwoStepHelp />}
        {step.message && <div className="error-card" role="alert">{step.message}</div>}
        <button className="primary-button" type="submit">Sign in</button>
      </form>
      : step.kind === "failed" ? <AuthCard eyebrow="Volt" title={connecting ? "Your account wasn't connected" : "You're not signed in"}>
        <div className="error-card" role="alert">{step.message}</div>
        {connecting ? <Link className="primary-button" to={SETTINGS_ROUTE} replace>Back to settings</Link> : <SignInAgain trip={trip} />}
      </AuthCard>
      : auth.is_authenticated ? <AuthCard eyebrow="Volt" title="You're signed in"><Link className="primary-button" to={PLAYER_ROOT_ROUTE} replace>Open Volt</Link></AuthCard>
      : <AuthCard eyebrow="Volt" title="Start again" body="This page only works on the way back from signing in somewhere else."><SignInAgain trip={trip} /></AuthCard>}
  </div>;
}

function SignInAgain({ trip }: { trip: ReturnType<typeof readSingleSignOnTrip> }) {
  if (trip?.returnTo.startsWith("/admin")) return <a className="primary-button" href={trip.returnTo}>Back to sign in</a>;
  return <Link className="primary-button" to={PLAYER_SIGN_IN_ROUTE} state={{ from: trip?.returnTo, switchAccount: true }} replace>Back to sign in</Link>;
}

function refusalMessage(refusal: string, name: string): string {
  if (refusal === "access_denied") return `Signing in with ${name} was cancelled or refused there. Try again, or use your Volt password.`;
  // Anybody can put words in an address, so only the kind of code the standard uses is shown.
  const code = /^[a-z_]{1,40}$/.test(refusal) ? ` (${refusal})` : "";
  return `Signing in with ${name} didn't work${code}. Try again, or use your Volt password. If it keeps happening, tell the person who runs this server.`;
}

export type MySingleSignOn = { provider: SingleSignOnProvider | null; connectedAs: string | null; hasPassword: boolean };

export function useMySingleSignOn(accessToken: string | null) {
  const [mine, setMine] = useState<MySingleSignOn | null>(null);
  const load = useCallback(async () => {
    if (!accessToken) return;
    try {
      setMine((await accountRequest<{ mySingleSignOn: MySingleSignOn }>(MINE, {}, accessToken)).mySingleSignOn);
    } catch { /* Everything else on the page works without it. */ }
  }, [accessToken]);
  useEffect(() => { void load(); }, [load]);
  return { mine, reload: load };
}

/** For people who joined through the provider: every change here asks for a password. */
export function NoPasswordNote({ mine }: { mine: MySingleSignOn }) {
  return <div className="settings-form">
    <h3>Password</h3>
    <p>You sign in with {mine.provider?.name ?? "another service"} and don't have a Volt password. You need one to set a PIN or two-step sign-in, and to get in when {mine.provider?.name ?? "that service"} isn't working. Ask the person who runs this server for a password reset link.</p>
  </div>;
}

export function SingleSignOnSettings({ auth, mine, reload }: { auth: AuthSnapshot; mine: MySingleSignOn; reload: () => Promise<void> }) {
  const [password, setPassword] = useState("");
  const { busy, run, notice } = useChange();
  const { leaving, stuck, go } = useSingleSignOnTrip();
  const justConnected = (useLocation().state as { singleSignOnConnected?: boolean } | null)?.singleSignOnConnected === true;
  const { provider, connectedAs, hasPassword } = mine;
  if (!provider && !connectedAs) return null;
  const name = provider?.name ?? "Single sign-on";
  const elsewhere = provider && !provider.addresses.includes(window.location.origin) ? provider.addresses[0] : undefined;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (connectedAs) {
      return void run(`Disconnected. Sign in with your Volt password from now on.`, async () => {
        await accountRequest(DISCONNECT, { currentPassword: password }, auth.access_token);
        setPassword("");
        await reload();
      });
    }
    void run("", () => go({ name, returnTo: SETTINGS_ROUTE, connecting: true }, async () =>
      (await accountRequest<{ startSingleSignOnConnection: string }>(CONNECT, { currentPassword: password, address: window.location.origin }, auth.access_token)).startSingleSignOnConnection));
  };

  return <form className="settings-form" onSubmit={submit}>
    <h3>{provider ? `Sign in with ${name}` : name}</h3>
    {connectedAs ? <p>{justConnected && <strong>Connected. </strong>}You can sign in as {connectedAs}{hasPassword ? ", or with your Volt password" : ""}.{provider ? "" : " It is turned off on this server right now."}</p>
      : <p>Connect your {name} account, so that you can sign in without your Volt password.</p>}
    {!connectedAs && insideVoltApp() ? <p>To connect it, open Volt in your web browser.</p>
      : !connectedAs && elsewhere ? <p>To connect it, open <a href={`${elsewhere}${SETTINGS_ROUTE}`}>{new URL(elsewhere).host}</a>, where {name} works.</p>
      : hasPassword ? <>
        <input type="text" name="username" autoComplete="username" value={auth.viewer?.profile.username ?? ""} readOnly hidden />
        <PasswordField label="Your Volt password" value={password} required autoComplete="current-password" onChange={event => setPassword(event.target.value)} />
        {stuck && <p role="alert" className="error-card">The page of {name} didn't open. If you're using a Volt app, do this in your web browser instead.</p>}
        <button className="secondary-button" type="submit" disabled={busy || leaving || !password}>
          {connectedAs ? (busy ? "Disconnecting…" : "Disconnect") : leaving || busy ? `Opening ${name}…` : `Connect ${name}`}</button>
      </> : null}
    {notice}
  </form>;
}
