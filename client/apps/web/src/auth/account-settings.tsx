import { useCallback, useEffect, useState, type FormEvent } from "react";
import { PLAYER_SIGN_IN_ROUTE, type AuthSnapshot, locale, t } from "@volt/web-foundation";
import { PasswordField } from "@volt/web-ui";

import { isTelevision } from "../device";
import type { VoltRuntimeLike } from "../runtime/module";
import { accountRequest } from "./account-request";
import { AccountSecurity } from "./account-security";
import { NewPasswordFields } from "./forms";
import { NoPasswordNote, SingleSignOnSettings, useMySingleSignOn } from "./single-sign-on";
import { useChange } from "./use-change";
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

export function AccountSettings({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const [devicesVersion, setDevicesVersion] = useState(0);
  const profile = auth.viewer?.profile;
  const television = isTelevision(navigator.userAgent);
  const { mine, reload } = useMySingleSignOn(television ? null : auth.access_token);
  if (!profile) return null;
  // The server refuses account management from TV sign-ins, and passwords are slow to type there.
  if (television) {
    return <p className="settings-note">{t("Use VOLT on a phone or computer to change your name, password, PIN or two-step sign-in, or to see where you’re signed in.")}</p>;
  }
  return <>
    <NameForm runtime={runtime} auth={auth} />
    {mine?.hasPassword === false ? <NoPasswordNote mine={mine} /> : <>
      <PasswordForm runtime={runtime} auth={auth} />
      <AccountSecurity auth={auth} onSessionsEnded={() => setDevicesVersion(value => value + 1)} />
    </>}
    {mine && <SingleSignOnSettings auth={auth} mine={mine} reload={reload} />}
    <Devices key={devicesVersion} runtime={runtime} auth={auth} />
  </>;
}

type SectionProps = { runtime: VoltRuntimeLike; auth: AuthSnapshot };

function NameForm({ runtime, auth }: SectionProps) {
  const profile = auth.viewer!.profile;
  const [name, setName] = useState(profile.display_name);
  const { busy, run, notice } = useChange();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(t("Name saved."), async () => {
      await accountRequest(RENAME, { userId: profile.id, displayName: name.trim() }, auth.access_token);
      await runtime.refreshBrowserSession(profile.id);
      await rememberSignedInAccount(runtime, readActiveAccount()?.serverId ?? LOCAL_SERVER_ID);
    });
  };
  return <form className="settings-form" onSubmit={submit}>
    <h3>{t("Your name")}</h3>
    <label>{t("Display name")}<input value={name} maxLength={64} autoComplete="name" onChange={event => setName(event.target.value)} /></label>
    {notice}
    <button className="secondary-button" type="submit" disabled={busy || !name.trim() || name.trim() === profile.display_name}>{busy ? t("Saving…") : t("Save name")}</button>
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
    if (!current) return fail(t("Enter your current password."));
    const problem = passwordProblem(password, confirmation);
    if (problem) return fail(problem);
    void run(t("Password changed. Your other devices have to sign in again."), async () => {
      await accountRequest(CHANGE_PASSWORD, { input: { currentPassword: current, newPassword: password } }, auth.access_token);
      setCurrent(""); setPassword(""); setConfirmation("");
      // The change replaced this browser's session cookie; pick up the new session.
      await runtime.refreshBrowserSession(profile.id);
    });
  };
  return <form className="settings-form" noValidate onSubmit={submit}>
    <h3>{t("Password")}</h3>
    <input type="text" name="username" autoComplete="username" value={profile.username} readOnly hidden />
    <PasswordField label={t("Current password")} value={current} autoComplete="current-password" onChange={event => setCurrent(event.target.value)} />
    <NewPasswordFields password={password} confirmation={confirmation} onPassword={setPassword} onConfirmation={setConfirmation} />
    {notice}
    <button className="secondary-button" type="submit" disabled={busy}>{busy ? t("Saving…") : t("Change password")}</button>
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

  const signOutEverywhere = () => run(t("Signed out."), async () => {
    await accountRequest(SIGN_OUT_EVERYWHERE, { userId }, auth.access_token);
    const active = readActiveAccount();
    if (active) await runtime.signOutSavedAccount?.(active.serverId, userId).catch(() => false);
    writeActiveAccount(null);
    // This session is over too, so start again from a clean page.
    window.location.assign(PLAYER_SIGN_IN_ROUTE);
  });

  return <div className="settings-form">
    <h3>{t("Signed-in devices")}</h3>
    {loadError ? <p role="alert" className="error-card">{loadError}</p> : !devices ? <p role="status">{t("Loading…")}</p> :
      <ul className="settings-group settings-devices">{devices.map(session => {
        const name = session.device?.name ?? t("Unknown device");
        const here = session.id === auth.session?.id;
        return <li key={session.id}><span><strong>{name}</strong><small>{here ? t("This device") : t("Last used {date}", { date: new Date(Number(session.lastSeenAtMs)).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" }) })}</small></span>
          {!here && <button type="button" className="text-button" disabled={busy} aria-label={t("Sign out {name}", { name })}
            onClick={() => void run(t("{name} was signed out.", { name }), async () => {
              await accountRequest(SIGN_OUT_DEVICE, { sessionId: session.id }, auth.access_token);
              await load();
            })}>{t("Sign out")}</button>}</li>;
      })}</ul>}
    {notice}
    {confirming ? <div role="group" aria-label={t("Sign out everywhere")} className="settings-confirm">
      <p>{t("Sign out of every device, including this one?")}</p>
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void signOutEverywhere()}>{busy ? t("Signing out…") : t("Sign out everywhere")}</button>
      <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={() => setConfirming(false)}>{t("Cancel")}</button>
    </div> : <button type="button" className="secondary-button" onClick={() => setConfirming(true)}>{t("Sign out everywhere…")}</button>}
  </div>;
}
