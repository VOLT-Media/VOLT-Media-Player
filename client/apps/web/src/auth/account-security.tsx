import { t } from "@volt/web-foundation";
import { useCallback, useEffect, useState, type FormEvent } from "react";
import type { AuthSnapshot } from "@volt/web-foundation";
import { PasswordField, authenticatorLink, spacedKey, rich } from "@volt/web-ui";

import { accountRequest } from "./account-request";
import { QrCode } from "./quick-connect";
import { errorMessage } from "./session";
import { useChange } from "./use-change";

const STATUS = "query MyAccountSecurity{authenticatorEnabled viewer{profileSettings{pinEnabled}}}";
const SET_PIN = "mutation SetMyPin($currentPassword:String!,$newPin:String){setMyPin(currentPassword:$currentPassword,newPin:$newPin){pinEnabled}}";
const BEGIN = "mutation BeginAuthenticator($currentPassword:String!){beginAuthenticator(currentPassword:$currentPassword)}";
const CONFIRM = "mutation ConfirmAuthenticator($currentPassword:String!,$code:String!){confirmAuthenticator(currentPassword:$currentPassword,code:$code)}";
const DISABLE = "mutation DisableAuthenticator($currentPassword:String!,$code:String!){disableAuthenticator(currentPassword:$currentPassword,code:$code)}";

type Security = { pinEnabled: boolean; twoStepEnabled: boolean };
type Setup = { secret: string; recoveryCodes: string[] };

/** The account PIN and two-step sign-in, which everyone manages for themselves. */
export function AccountSecurity({ auth, onSessionsEnded }: { auth: AuthSnapshot; onSessionsEnded: () => void }) {
  const [security, setSecurity] = useState<Security | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const token = auth.access_token;
  const username = auth.viewer!.profile.username;

  const load = useCallback(async () => {
    setLoadError(null);
    try {
      const data = await accountRequest<{ authenticatorEnabled: boolean; viewer: { profileSettings: { pinEnabled: boolean } } | null }>(STATUS, {}, token);
      setSecurity({ pinEnabled: data.viewer?.profileSettings.pinEnabled ?? false, twoStepEnabled: data.authenticatorEnabled });
    } catch (caught) {
      setLoadError(errorMessage(caught));
    }
  }, [token]);
  useEffect(() => { void load(); }, [load]);

  if (!security) {
    return <div className="settings-form">
      <h3>{t("PIN and two-step sign-in")}</h3>
      {loadError ? <>
        <p role="alert" className="error-card">{loadError}</p>
        <button type="button" className="secondary-button" onClick={() => void load()}>{t("Try again")}</button>
      </> : <p role="status">{t("Loading…")}</p>}
    </div>;
  }
  return <>
    <PinForm token={token} username={username} enabled={security.pinEnabled}
      onChanged={pinEnabled => setSecurity({ ...security, pinEnabled })} />
    <TwoStepForm token={token} username={username} enabled={security.twoStepEnabled}
      onChanged={twoStepEnabled => { setSecurity({ ...security, twoStepEnabled }); if (twoStepEnabled) onSessionsEnded(); }} />
  </>;
}

type FormProps = { token: string | null | undefined; username: string; enabled: boolean; onChanged: (enabled: boolean) => void };

function PinForm({ token, username, enabled, onChanged }: FormProps) {
  const [password, setPassword] = useState("");
  const [pin, setPin] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const { busy, run, fail, notice } = useChange();

  const save = (newPin: string | null) => {
    if (!password) return fail(t("Enter your current password."));
    void run(newPin ? t("PIN saved. Your other devices will ask for it.") : t("PIN removed."), async () => {
      const data = await accountRequest<{ setMyPin: { pinEnabled: boolean } }>(SET_PIN, { currentPassword: password, newPin }, token);
      setPassword(""); setPin(""); setConfirmation("");
      onChanged(data.setMyPin.pinEnabled);
    });
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!/^[0-9]{4,6}$/.test(pin)) return fail(t("Choose a PIN with 4 to 6 digits."));
    if (pin !== confirmation) return fail(t("The PINs don't match."));
    save(pin);
  };

  return <form className="settings-form" aria-label={t("Account PIN")} noValidate onSubmit={submit}>
    <h3>{t("Account PIN")}</h3>
    <p>{enabled ? t("Your PIN is on. On a shared device, a PIN stops other people from switching to your account.")
      : t("Your PIN is off. On a shared device, a PIN stops other people from switching to your account.")}</p>
    <input type="text" name="username" autoComplete="username" value={username} readOnly hidden />
    <PasswordField label={t("Current password")} value={password} autoComplete="current-password" onChange={event => setPassword(event.target.value)} />
    <label>{enabled ? t("New PIN") : "PIN"}<input type="password" inputMode="numeric" autoComplete="off" maxLength={6} placeholder={t("4 to 6 digits")} value={pin} onChange={event => setPin(event.target.value)} /></label>
    <label>{t("Type the PIN again")}<input type="password" inputMode="numeric" autoComplete="off" maxLength={6} value={confirmation} onChange={event => setConfirmation(event.target.value)} /></label>
    {notice}
    <div className="settings-confirm">
      <button className="secondary-button" type="submit" disabled={busy}>{busy ? t("Saving…") : enabled ? t("Change PIN") : t("Set PIN")}</button>
      {enabled ? <button className="secondary-button" type="button" disabled={busy} onClick={() => save(null)}>{t("Remove PIN")}</button> : null}
    </div>
  </form>;
}

function TwoStepForm({ token, username, enabled, onChanged }: FormProps) {
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [setup, setSetup] = useState<Setup | null>(null);
  const [saved, setSaved] = useState(false);
  const [copied, setCopied] = useState("");
  const { busy, run, fail, clear, notice } = useChange();

  const reset = () => { setPassword(""); setCode(""); setSetup(null); setSaved(false); setCopied(""); };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!password) return fail(t("Enter your current password."));
    if (!enabled && !setup) {
      return void run("", async () => {
        const data = await accountRequest<{ beginAuthenticator: Setup }>(BEGIN, { currentPassword: password }, token);
        setSetup(data.beginAuthenticator);
      });
    }
    if (setup && !saved) return fail(t("Save your recovery codes first, then tick the box."));
    if (!code.trim()) return fail(t("Enter the code from your authenticator app."));
    void run(enabled ? t("Two-step sign-in is off.") : t("Two-step sign-in is on. Your other devices have to sign in again."), async () => {
      await accountRequest(enabled ? DISABLE : CONFIRM, { currentPassword: password, code }, token);
      reset();
      onChanged(!enabled);
    });
  };
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(setup!.recoveryCodes.join("\n"));
      setCopied(t("Copied."));
    } catch {
      // Browsers only allow the clipboard on https or localhost.
      setCopied(t("This browser can't copy from here. Select the codes and copy them."));
    }
  };

  return <form className="settings-form" aria-label={t("Two-step sign-in")} noValidate onSubmit={submit}>
    <h3>{t("Two-step sign-in")}</h3>
    <p>{enabled ? t("On. Signing in with your password also needs a code from your authenticator app.") :
      t("Off. Turn it on to ask for a code from an authenticator app as well as your password.")}</p>
    <input type="text" name="username" autoComplete="username" value={username} readOnly hidden />
    <PasswordField label={t("Current password")} value={password} autoComplete="current-password" readOnly={setup !== null} onChange={event => setPassword(event.target.value)} />
    {setup ? <>
      <p>{t("1. Scan this with an authenticator app on your phone.")}</p>
      <QrCode value={authenticatorLink(setup.secret, username)} label={t("QR code for your authenticator app")} />
      <p>{rich("Can't scan it? Add an account named Volt with this key: {code}", { code: <code className="settings-key">{spacedKey(setup.secret)}</code> })}</p>
      <p>{t("2. Save these recovery codes somewhere private. Each one gets you in once if you lose your phone, and they won't be shown again.")}</p>
      <ul className="settings-codes" aria-label={t("Recovery codes")}>{setup.recoveryCodes.map(value => <li key={value}><code>{value}</code></li>)}</ul>
      <div className="settings-confirm"><button type="button" className="secondary-button" onClick={() => void copy()}>{t("Copy recovery codes")}</button><span role="status">{copied}</span></div>
      <label className="settings-check"><input type="checkbox" checked={saved} onChange={event => setSaved(event.target.checked)} />{t("I saved my recovery codes")}</label>
      <p>{t("3. Type the code your app shows now. Setup ends after ten minutes.")}</p>
    </> : null}
    {setup || enabled ? <label>{enabled ? t("Authenticator or recovery code") : t("Six-digit code")}<input autoComplete="one-time-code" inputMode={enabled ? undefined : "numeric"} maxLength={enabled ? 32 : 7} value={code} onChange={event => setCode(event.target.value)} /></label> : null}
    {notice}
    <div className="settings-confirm">
      <button className="secondary-button" type="submit" disabled={busy}>{busy ? t("Working…") : enabled ? t("Turn off two-step sign-in") : setup ? t("Turn on two-step sign-in") : t("Set up two-step sign-in")}</button>
      {setup ? <button className="secondary-button" type="button" disabled={busy} onClick={() => { reset(); clear(); }}>{t("Cancel")}</button> : null}
    </div>
  </form>;
}
