import { msg, t } from "@volt/web-foundation";
import { FormEvent, useEffect, useState } from "react";
import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useInvalidation } from "../invalidation";
import { useSessionClient } from "../session";

export type AccountProfile = {
  ageGroup: "ADULT" | "OLDER_TEEN" | "YOUNGER_TEEN" | "KID";
  pinEnabled: boolean;
  maxUkAge?: number | null;
  hideUnrated?: boolean;
};
const limits: Record<AccountProfile["ageGroup"], number | null> = {ADULT:null, OLDER_TEEN:15, YOUNGER_TEEN:12, KID:8};
const descriptions = {
  ADULT: msg("All titles, including unrated content."),
  OLDER_TEEN: msg("Titles rated up to 15. Unrated titles are hidden."),
  YOUNGER_TEEN: msg("Titles rated up to 12. Unrated titles are hidden."),
  KID: msg("U and PG titles. Unrated titles are hidden."),
};

export function AccountProfileSettings({ userId, profile, admin, editable }: {
  userId: string; profile?: AccountProfile; admin: boolean; editable: boolean;
}) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const [age, setAge] = useState<AccountProfile["ageGroup"]>(profile?.ageGroup ?? "ADULT");
  const [maximum, setMaximum] = useState<number | null>(null);
  const [hideUnrated, setHideUnrated] = useState(false);
  const [pin, setPin] = useState("");
  const [confirm, setConfirm] = useState("");
  const [remove, setRemove] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [resetPrompt, setResetPrompt] = useState(false);
  const [temporaryPin, setTemporaryPin] = useState("");
  useEffect(() => { setTemporaryPin(""); setResetPrompt(false); setSaved(false); }, [userId]);
  async function resetPin() {
    if (busy) return;
    setBusy(true); setError(null); setTemporaryPin("");
    try {
      const bytes = new Uint32Array(1);
      // Rejection sampling keeps leading zeroes and every six-digit code equally likely.
      do { crypto.getRandomValues(bytes); } while (bytes[0]! >= 4294000000);
      const newPin = String(bytes[0]! % 1000000).padStart(6, "0");
      await expectGraphqlResult(client.mutation(`mutation ResetAccountPin($input: SetAccountProfileInput!) {
        setAccountProfile(input: $input) { pinEnabled }
      }`, {input:{userId, ageGroup: profile?.ageGroup ?? "ADULT", newPin}}).toPromise());
      setTemporaryPin(newPin); setResetPrompt(false); setPin(""); setConfirm(""); setRemove(false);
      invalidate(["identity","sessions","audit"]);
    } catch (cause) { setError(graphqlErrorMessage(cause as Error)); }
    finally { setBusy(false); }
  }
  useEffect(() => {
    const preset = profile?.ageGroup ?? "ADULT";
    setMaximum(profile?.maxUkAge === undefined ? limits[preset] : profile.maxUkAge);
    setHideUnrated(profile?.hideUnrated ?? preset !== "ADULT");
    setAge(preset); setPin(""); setConfirm(""); setRemove(false); setError(null);
  }, [userId, profile?.ageGroup, profile?.pinEnabled, profile?.maxUkAge, profile?.hideUnrated]);

  async function save(event: FormEvent) {
    event.preventDefault();
    setError(null); setSaved(false);
    if (pin && !/^[0-9]{4,6}$/.test(pin)) { setError(t("Choose a PIN with 4 to 6 digits.")); return; }
    if (pin && pin !== confirm) { setError(t("The PINs do not match.")); return; }
    setBusy(true);
    try {
      await expectGraphqlResult(client.mutation(`mutation SetAccountProfile($input: SetAccountProfileInput!) {
        setAccountProfile(input: $input) { ageGroup pinEnabled }
      }`, { input: { userId, ageGroup: age, ...(maximum !== limits[age] || hideUnrated !== (age !== "ADULT") || profile?.hideUnrated !== undefined ? {maxUkAge: maximum, hideUnrated} : {}), ...(remove ? { removePin: true } : pin ? { newPin: pin } : {}) } }).toPromise());
      setPin(""); setConfirm(""); setRemove(false); setSaved(true);
      invalidate(["identity", "sessions", "audit"]);
    } catch (caught) { setError(graphqlErrorMessage(caught as Error)); }
    finally { setBusy(false); }
  }

  return <form className="stack account-profile-settings" onSubmit={event => void save(event)}>
    <h3>{t("Viewing & account PIN")}</h3>
    <label>{t("Age group")}
      <select value={age} disabled={!editable || busy || admin} onChange={event => { const preset = event.target.value as AccountProfile["ageGroup"]; setAge(preset); setMaximum(limits[preset]); setHideUnrated(preset !== "ADULT"); setSaved(false); }}>
        <option value="ADULT">{t("Adult")}</option><option value="OLDER_TEEN">{t("Older Teen")}</option>
        <option value="YOUNGER_TEEN">{t("Younger Teen")}</option><option value="KID">{t("Kid")}</option>
      </select>
    </label>
    <label>{t("Maximum UK certification")}
      <select value={maximum ?? ""} disabled={!editable || busy || admin} onChange={event => {setMaximum(event.target.value === "" ? null : Number(event.target.value)); setSaved(false);}}>
        <option value="">{t("No limit")}</option><option value="0">U</option><option value="8">{t("PG")}</option><option value="12">12 / 12A</option><option value="15">15</option><option value="18">18</option>
      </select>
    </label>
    <label className="checkbox-field"><input type="checkbox" checked={hideUnrated} disabled={!editable || busy || admin} onChange={event => {setHideUnrated(event.target.checked); setSaved(false);}} />{t("Hide unrated titles")}</label>
    <p className="muted">{maximum === limits[age] && hideUnrated === (age !== "ADULT") ? t(descriptions[age]) : t("Custom viewing limits.")}{" "}{admin ? t("Admin accounts always use Adult.") : t("Applies to browsing, recommendations and playback on every device.")}</p>
    <p>{profile?.pinEnabled ? t("Account PIN is on.") : t("Account PIN is off.")}{" "}{t("A PIN locks this profile when switching accounts. Your password is still required to sign in on a new device.")}</p>
    {editable ? <>
      {temporaryPin && <div className="stack" role="status"><span>{t("New PIN · shown once")}</span><code>{temporaryPin}</code>
        <button type="button" className="secondary-button" onClick={() => setTemporaryPin("")}>{t("Dismiss PIN")}</button></div>}
      {resetPrompt ? <div className="row-actions"><span>{t("Replace the account PIN and lock this profile on its devices?")}</span>
        <button type="button" disabled={busy} className="secondary-button secondary-button--danger" onClick={() => void resetPin()}>{t("Confirm PIN reset")}</button>
        <button type="button" disabled={busy} className="secondary-button" onClick={() => setResetPrompt(false)}>{t("Cancel")}</button></div> :
        <button type="button" disabled={busy} className="secondary-button" onClick={() => setResetPrompt(true)}>{t("Generate new PIN")}</button>}
      <label>{profile?.pinEnabled ? t("Replace PIN (optional)") : t("Account PIN (optional)")}
        <input type="password" inputMode="numeric" autoComplete="new-password" maxLength={6} disabled={busy || remove} value={pin} onChange={event => { setPin(event.target.value); setSaved(false); }} placeholder={t("4–6 digits")} />
      </label>
      {pin ? <label>{t("Confirm PIN")}<input type="password" inputMode="numeric" autoComplete="new-password" maxLength={6} value={confirm} disabled={busy} onChange={event => setConfirm(event.target.value)} /></label> : null}
      {profile?.pinEnabled ? <label className="checkbox-field"><input type="checkbox" checked={remove} disabled={busy} onChange={event => { setRemove(event.target.checked); setPin(""); setConfirm(""); setSaved(false); }} />{t("Remove account PIN")}</label> : null}
      <p className="muted">{t("Leave the PIN blank to keep it unchanged. Changing a PIN locks this account on its other devices until the new PIN is entered.")}</p>
      {error ? <p className="error-card" role="alert">{error}</p> : null}
      {saved ? <p role="status">{t("Account settings saved.")}</p> : null}
      <button className="primary-button" disabled={busy} type="submit">{busy ? t("Saving…") : t("Save account settings")}</button>
    </> : <p className="permission-note">{t("Only an administrator can change these settings, and only the owner can change the owner’s. Everyone can set their own PIN in the player, under Settings and Account.")}</p>}
  </form>;
}
