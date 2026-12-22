import { useCallback, useEffect, useState, type FormEvent } from "react";
import { PLAYER_SIGN_IN_ROUTE, type AuthSnapshot } from "@volt/web-foundation";
import { PasswordField } from "@volt/web-ui";

import { isTelevision } from "../device";
import type { VoltRuntimeLike } from "../runtime/module";
import { accountRequest } from "./account-request";
import { NewPasswordFields } from "./forms";
import { LOCAL_SERVER_ID, errorMessage, passwordProblem, readActiveAccount, rememberSignedInAccount, writeActiveAccount } from "./session";

type SignedInDevice = {
  id: string;
  userId: string;
  revoked: boolean;
  lastSeenAtMs: number | string;
  device: { name: string; platform: string } | null;
};

const DEVICES = "query MyDevices{sessions{id userId revoked lastSeenAtMs device{name platform}}}";
const RENAME = "mutation RenameMe($userId:String!,$displayName:String!){setUserDisplayName(userId:$userId,displayName:$displayName){id}}";
const CHANGE_PASSWORD = "mutation ChangeMyPassword($input:ChangeMyPasswordInput!){changeMyPassword(input:$input){viewer{id}}}";
const SIGN_OUT_DEVICE = "mutation SignOutDevice($sessionId:String!){signOut(sessionId:$sessionId)}";
const SIGN_OUT_EVERYWHERE = "mutation SignMeOutEverywhere($userId:String!){revokeUserSessions(userId:$userId)}";

/** One change at a time, with its outcome next to the form it belongs to. */
function useChange() {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ tone: "status" | "alert"; text: string } | null>(null);
  const run = async (done: string, body: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setMessage(null);
    try {
      await body();
      setMessage({ tone: "status", text: done });
    } catch (caught) {
      setMessage({ tone: "alert", text: errorMessage(caught) });
    } finally {
      setBusy(false);
    }
  };
  const fail = (text: string) => setMessage({ tone: "alert", text });
  return { busy, run, fail, notice: message && <p role={message.tone} className={message.tone === "alert" ? "error-card" : "settings-saved"}>{message.text}</p> };
}

export function AccountSettings({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const profile = auth.viewer?.profile;
  if (!profile) return null;
  // The server refuses account management from TV sign-ins, and passwords are slow to type there.
  if (isTelevision(navigator.userAgent)) {
    return <p className="settings-note">Use Volt on a phone or computer to change your name or password, or to see where you’re signed in.</p>;
  }
  return <>
    <NameForm runtime={runtime} auth={auth} />
    <PasswordForm runtime={runtime} auth={auth} />
    <Devices runtime={runtime} auth={auth} />
  </>;
}

type SectionProps = { runtime: VoltRuntimeLike; auth: AuthSnapshot };

function NameForm({ runtime, auth }: SectionProps) {
  const profile = auth.viewer!.profile;
  const [name, setName] = useState(profile.display_name);
  const { busy, run, notice } = useChange();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run("Name saved.", async () => {
      await accountRequest(RENAME, { userId: profile.id, displayName: name.trim() }, auth.access_token);
      await runtime.refreshBrowserSession(profile.id);
      await rememberSignedInAccount(runtime, readActiveAccount()?.serverId ?? LOCAL_SERVER_ID);
    });
  };
  return <form className="settings-form" onSubmit={submit}>
    <h3>Your name</h3>
    <label>Display name<input value={name} maxLength={64} autoComplete="name" onChange={event => setName(event.target.value)} /></label>
    {notice}
    <button className="secondary-button" type="submit" disabled={busy || !name.trim() || name.trim() === profile.display_name}>{busy ? "Saving…" : "Save name"}</button>
  </form>;
}

function PasswordForm({ runtime, auth }: SectionProps) {
  const profile = auth.viewer!.profile;
  const [current, setCurrent] = useState("");
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const { busy, run, fail, notice } = useChange();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!current) return fail("Enter your current password.");
    const problem = passwordProblem(password, confirmation);
    if (problem) return fail(problem);
    void run("Password changed. Your other devices have to sign in again.", async () => {
      await accountRequest(CHANGE_PASSWORD, { input: { currentPassword: current, newPassword: password } }, auth.access_token);
      setCurrent(""); setPassword(""); setConfirmation("");
      // The change replaced this browser's session cookie; pick up the new session.
      await runtime.refreshBrowserSession(profile.id);
    });
  };
  return <form className="settings-form" noValidate onSubmit={submit}>
    <h3>Password</h3>
    <input type="text" name="username" autoComplete="username" value={profile.username} readOnly hidden />
    <PasswordField label="Current password" value={current} autoComplete="current-password" onChange={event => setCurrent(event.target.value)} />
    <NewPasswordFields password={password} confirmation={confirmation} onPassword={setPassword} onConfirmation={setConfirmation} />
    {notice}
    <button className="secondary-button" type="submit" disabled={busy}>{busy ? "Saving…" : "Change password"}</button>
  </form>;
}

function Devices({ runtime, auth }: SectionProps) {
  const userId = auth.viewer!.profile.id;
  const [devices, setDevices] = useState<SignedInDevice[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const { busy, run, notice } = useChange();

  const load = useCallback(async () => {
    try {
      const data = await accountRequest<{ sessions: SignedInDevice[] }>(DEVICES, {}, auth.access_token);
      setDevices(data.sessions.filter(session => session.userId === userId && !session.revoked));
      setLoadError(null);
    } catch (caught) {
      setLoadError(errorMessage(caught));
    }
  }, [auth.access_token, userId]);
  useEffect(() => { void load(); }, [load]);

  const signOutEverywhere = () => run("Signed out.", async () => {
    await accountRequest(SIGN_OUT_EVERYWHERE, { userId }, auth.access_token);
    const active = readActiveAccount();
    if (active) await runtime.signOutSavedAccount?.(active.serverId, userId).catch(() => false);
    writeActiveAccount(null);
    // This session is over too, so start again from a clean page.
    window.location.assign(PLAYER_SIGN_IN_ROUTE);
  });

  return <div className="settings-form">
    <h3>Signed-in devices</h3>
    {loadError ? <p role="alert" className="error-card">{loadError}</p> : !devices ? <p role="status">Loading…</p> :
      <ul className="settings-group settings-devices">{devices.map(session => {
        const name = session.device?.name ?? "Unknown device";
        const here = session.id === auth.session?.id;
        return <li key={session.id}><span><strong>{name}</strong><small>{here ? "This device" : `Last used ${new Date(Number(session.lastSeenAtMs)).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}`}</small></span>
          {!here && <button type="button" className="text-button" disabled={busy} aria-label={`Sign out ${name}`}
            onClick={() => void run(`${name} was signed out.`, async () => {
              await accountRequest(SIGN_OUT_DEVICE, { sessionId: session.id }, auth.access_token);
              await load();
            })}>Sign out</button>}</li>;
      })}</ul>}
    {notice}
    {confirming ? <div role="group" aria-label="Sign out everywhere" className="settings-confirm">
      <p>Sign out of every device, including this one?</p>
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void signOutEverywhere()}>{busy ? "Signing out…" : "Sign out everywhere"}</button>
      <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={() => setConfirming(false)}>Cancel</button>
    </div> : <button type="button" className="secondary-button" onClick={() => setConfirming(true)}>Sign out everywhere…</button>}
  </div>;
}
