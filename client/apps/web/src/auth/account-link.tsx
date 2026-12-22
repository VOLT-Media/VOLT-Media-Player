import { FormEvent, useEffect, useMemo, useState } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { PLAYER_ROOT_ROUTE, PLAYER_SIGN_IN_ROUTE, browserDeviceId } from "@volt/web-foundation";

import { BrowserTransportAdapter } from "../runtime/adapters";
import type { AuthSnapshot, VoltRuntimeLike } from "../runtime/module";
import { AuthCard, NewAccountForm, NewPasswordFields, type NewAccountInput } from "./forms";
import { SESSION_HINT_KEY } from "./quick-connect";
import {
  LOCAL_SERVER_ID,
  browserClientDevice,
  errorMessage,
  isClientNotAuthorized,
  parseServerIdentity,
  passwordProblem,
  rememberSignedInAccount,
} from "./session";

/** Where invite and password reset links land. The token stays in the URL
 * fragment, which browsers never send to servers or proxies. */
export const ACCOUNT_LINK_ROUTE = "/player/join";

type AccountLinkPreview = {
  kind: "INVITE" | "PASSWORD_RESET";
  serverName: string;
  createdBy: string | null;
  username: string | null;
  expiresAt: string;
};

type GraphqlResult<T> = { data?: T | null; errors?: Array<{ message?: string; extensions?: { code?: string } }> };

const PREVIEW = "query AccountLink($token:String!){accountLink(token:$token){kind serverName createdBy username expiresAt}}";
const ACCEPT = "mutation AcceptInviteBrowser($input:AcceptInviteInput!){acceptInviteBrowser(input:$input){viewer{profile{id}}}}";
const RESET = "mutation ResetPasswordWithLink($token:String!,$newPassword:String!,$device:DeviceRegistrationInput!){resetPasswordWithLink(token:$token,newPassword:$newPassword,device:$device)}";

async function execute<T>(query: string, variables: Record<string, unknown>): Promise<T> {
  const result = (await new BrowserTransportAdapter(window.location.origin).execute({ query, variables })) as GraphqlResult<T>;
  const failure = result.errors?.[0];
  if (failure || !result.data) {
    throw Object.assign(new Error(failure?.message || "The server did not answer. Try again."), { code: failure?.extensions?.code });
  }
  return result.data;
}

type Device = ReturnType<typeof browserClientDevice>;

/** A browser that lost its cookies can't prove it is the device it was before,
 * so it registers as a new one instead. */
async function withDevice<T>(device: Device, send: (device: Device) => Promise<T>): Promise<T> {
  try {
    return await send(device);
  } catch (caught) {
    if (!isClientNotAuthorized(caught)) throw caught;
    device.clientDeviceId = browserDeviceId(true);
    return send(device);
  }
}

export function AccountLinkPage({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const token = useLocation().hash.slice(1);
  return <AccountLinkFlow key={token} token={token} runtime={runtime} auth={auth} />;
}

function AccountLinkFlow({ token, runtime, auth }: { token: string; runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const navigate = useNavigate();
  const device = useMemo(() => browserClientDevice(), []);
  const [link, setLink] = useState<AccountLinkPreview | null | undefined>(undefined);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!token) {
      setLink(null);
      return;
    }
    let active = true;
    setLoadError(null);
    execute<{ accountLink: AccountLinkPreview | null }>(PREVIEW, { token })
      .then((data) => { if (active) setLink(data.accountLink); })
      .catch((caught: unknown) => { if (active) setLoadError(errorMessage(caught)); });
    return () => { active = false; };
  }, [attempt, token]);

  const run = async (body: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await body();
    } catch (caught) {
      if ((caught as { code?: string }).code === "ACCOUNT_LINK_UNAVAILABLE") setLink(null);
      else setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  const finishSignIn = async () => {
    let serverId = LOCAL_SERVER_ID;
    try {
      serverId = parseServerIdentity(await runtime.loadServerIdentity?.())?.id ?? LOCAL_SERVER_ID;
    } catch {
      // The account still works; the picker files it under this server's address.
    }
    await rememberSignedInAccount(runtime, serverId);
    navigate(PLAYER_ROOT_ROUTE, { replace: true });
  };

  const join = (input: NewAccountInput) => run(async () => {
    const data = await withDevice(device, (current) =>
      execute<{ acceptInviteBrowser: { viewer: { profile: { id: string } } } }>(ACCEPT, { input: { token, ...input, device: current } }));
    // The account exists from here on, so a failure must not offer the form again.
    try {
      window.localStorage.setItem(SESSION_HINT_KEY, "1");
      await runtime.refreshBrowserSession(data.acceptInviteBrowser.viewer.profile.id);
      await finishSignIn();
    } catch {
      navigate(PLAYER_SIGN_IN_ROUTE, { replace: true, state: {
        username: input.username, switchAccount: auth.is_authenticated,
        notice: "Your account is ready. Sign in with the password you just chose.",
      } });
    }
  });

  const reset = (newPassword: string) => run(async () => {
    const data = await withDevice(device, (current) =>
      execute<{ resetPasswordWithLink: string }>(RESET, { token, newPassword, device: current }));
    const username = data.resetPasswordWithLink;
    try {
      await runtime.signInBrowser(username, newPassword, device);
      await finishSignIn();
    } catch {
      // A PIN or two-step verification still has to be entered by hand.
      navigate(PLAYER_SIGN_IN_ROUTE, { replace: true, state: {
        username, switchAccount: auth.is_authenticated, notice: "Your password was changed. Sign in with the new one.",
      } });
    }
  });

  return (
    <div className="sign-in-page auth-flow">
      <div className="auth-flow-brand" aria-hidden="true">
        <svg viewBox="0 0 28 42"><path d="M15 1H28L17 17H27L3 41L10 23H1Z" fill="currentColor" /></svg>
        <span>VOLT</span>
      </div>
      {loadError ? (
        <AuthCard eyebrow="Volt" title="Server unavailable">
          <div className="error-card" role="alert">{loadError}</div>
          <button className="primary-button" type="button" onClick={() => setAttempt((value) => value + 1)}>Try again</button>
        </AuthCard>
      ) : link === undefined ? (
        <AuthCard eyebrow="Volt" title="Opening your link"><p role="status">Checking the link…</p></AuthCard>
      ) : link === null ? (
        <AuthCard eyebrow="Volt" title="This link doesn't work"
          body="It may have expired, been used already or been cancelled. Ask the person who sent it for a new one, and check that the whole link was copied.">
          <Link className="primary-button" to={PLAYER_ROOT_ROUTE} replace>{auth.is_authenticated ? "Go to Volt" : "Go to sign in"}</Link>
        </AuthCard>
      ) : link.kind === "INVITE" ? (
        <NewAccountForm
          eyebrow={link.serverName}
          title={link.createdBy ? `${link.createdBy} invited you` : "You're invited"}
          body={<>
            Choose how you'll sign in to {link.serverName}. This invite works until {expiry(link.expiresAt)}.
            {auth.is_authenticated ? ` You're signed in as ${auth.viewer?.profile.display_name}; the new account is added next to it.` : null}
          </>}
          submitLabel="Create account"
          busyLabel="Creating account…"
          busy={busy}
          error={error}
          backLabel="I already have an account"
          onBack={() => navigate(PLAYER_SIGN_IN_ROUTE, { state: { switchAccount: auth.is_authenticated } })}
          onSubmit={join}
        />
      ) : (
        <ResetPasswordForm username={link.username ?? ""} serverName={link.serverName} expires={expiry(link.expiresAt)}
          busy={busy} error={error} onSubmit={reset} />
      )}
    </div>
  );
}

function expiry(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "it expires" : date.toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
}

function ResetPasswordForm({ username, serverName, expires, busy, error, onSubmit }: {
  username: string;
  serverName: string;
  expires: string;
  busy: boolean;
  error: string | null;
  onSubmit: (password: string) => Promise<void>;
}) {
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = passwordProblem(password, confirmation);
    setProblem(found);
    if (!found) void onSubmit(password);
  };
  return (
    <form className="auth-card" noValidate onSubmit={submit} aria-labelledby="auth-flow-title">
      <span className="eyebrow">{serverName}</span>
      <h1 id="auth-flow-title">Choose a new password</h1>
      <p>For <strong>@{username}</strong>. This signs the account out everywhere else. The link works once, until {expires}.</p>
      {/* Lets password managers file the new password under the right account. */}
      <input type="text" name="username" autoComplete="username" value={username} readOnly hidden />
      <NewPasswordFields password={password} confirmation={confirmation} onPassword={setPassword} onConfirmation={setConfirmation} />
      {problem ?? error ? <div className="error-card" role="alert">{problem ?? error}</div> : null}
      <button className="primary-button" type="submit" disabled={busy}>{busy ? "Saving…" : "Save password and sign in"}</button>
    </form>
  );
}
