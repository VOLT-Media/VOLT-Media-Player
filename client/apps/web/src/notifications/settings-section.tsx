import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { isTelevision } from "../device";
import { NotificationsError, savePreferences, testBrowser, type NotificationPreferences } from "./api";
import { readDeviceAlerts, turnOffDeviceAlerts, turnOnDeviceAlerts, type DeviceAlerts } from "./device-alerts";
import { useInbox } from "./inbox";
import "./notifications.css";

const problem = (reason: unknown, fallback: string) => reason instanceof NotificationsError ? reason.message : fallback;

function DeviceAlertsSettings() {
  const { inbox, token, refresh } = useInbox()!;
  const [alerts, setAlerts] = useState<DeviceAlerts | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; error?: boolean } | null>(null);
  useEffect(() => {
    if (!inbox) return;
    let active = true;
    readDeviceAlerts(inbox).then(next => { if (active) setAlerts(next); }).catch(() => undefined);
    return () => { active = false; };
  }, [inbox]);
  if (!inbox || !alerts) return null;
  if (alerts.kind === "unavailable") return <p className="settings-note">{alerts.reason === "insecure"
    ? t("Alerts on this device need a secure (https) address. The server’s owner can set one up under Remote access. Notifications still appear in VOLT.")
    : t("This browser can’t show alerts while VOLT is closed. Notifications still appear in VOLT, and the VOLT phone app can show them.")}</p>;

  async function run(work: () => Promise<unknown>, done: string | null, fallback: string) {
    setBusy(true); setMessage(null);
    try { await work(); if (done) setMessage({ text: done }); }
    catch (reason) { setMessage({ text: problem(reason, fallback), error: true }); }
    finally { await refresh(); setBusy(false); }
  }
  const on = alerts.state === "on";
  return <>
    <label className="settings-row">{t("Alerts on this device")}
      <input role="switch" type="checkbox" checked={on} disabled={busy || alerts.state === "blocked"} onChange={() => void run(
        () => on ? turnOffDeviceAlerts(token()) : turnOnDeviceAlerts(token(), inbox), null,
        on ? t("Alerts couldn’t be turned off. Try again.") : t("Alerts couldn’t be turned on. Check this device’s connection to the internet and try again."))} /></label>
    {alerts.state === "blocked" ? <p className="settings-note">{alerts.kind === "app" ? t("Notifications are blocked for VOLT. Allow them in this device’s settings, then come back here.")
      : t("Notifications are blocked for VOLT. Allow them in your browser’s settings for this site, then come back here.")}</p> : null}
    {on && alerts.kind === "browser" ? <div className="settings-row">{t("Check that alerts arrive")}
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void run(() => testBrowser(token()), t("Sent. It should appear in a few seconds."), t("The test couldn’t be sent."))}>{t("Send a test")}</button></div> : null}
    {on && alerts.kind === "app" ? <p className="settings-note">{t("The app looks for news every now and then, so an alert can take a while to arrive.")}</p> : null}
    {message ? <p className="settings-note" role={message.error ? "alert" : "status"}>{message.text}</p> : null}
  </>;
}

/** What someone is told about, and whether this device tells them. */
export function NotificationSettings() {
  const state = useInbox();
  const [error, setError] = useState("");
  if (!state?.inbox) return <div className="settings-group"><p className="settings-note" role="status">{state?.failed ? t("Notification settings couldn’t be loaded.") : t("Loading…")}
    {state?.failed ? <> <button type="button" className="text-button" onClick={() => void state.refresh()}>{t("Try again")}</button></> : null}</p></div>;
  const { inbox, token, change, refresh } = state;
  async function save(update: Partial<NotificationPreferences>) {
    const preferences = { ...inbox.preferences, ...update };
    setError("");
    change(current => ({ ...current, preferences }));
    try { await savePreferences(token(), preferences); }
    catch (reason) { setError(problem(reason, t("That couldn’t be saved. Try again."))); await refresh(); }
  }
  const toggle = (label: string, name: "newMovies" | "recordings" | "plugins" | "serverProblems") =>
    <label className="settings-row">{label}<input role="switch" type="checkbox" checked={inbox.preferences[name]}
      onChange={event => void save({ [name]: event.currentTarget.checked })} /></label>;
  return <div className="settings-group notification-settings">
    <label className="settings-row">{t("New episodes")}
      <select value={inbox.preferences.newEpisodes} onChange={event => void save({ newEpisodes: event.currentTarget.value as NotificationPreferences["newEpisodes"] })}>
        <option value="following">{t("Shows I watch or follow")}</option>
        <option value="all">{t("Every show")}</option>
        <option value="off">{t("Off")}</option>
      </select></label>
    {toggle(t("New movies"), "newMovies")}
    {toggle(t("My recordings"), "recordings")}
    {inbox.hearsPlugins ? toggle(t("Plugins"), "plugins") : null}
    {inbox.hearsServerProblems ? toggle(t("Server problems"), "serverProblems") : null}
    {isTelevision(navigator.userAgent) ? null : <DeviceAlertsSettings />}
    {error ? <p className="settings-note" role="alert">{error}</p> : null}
  </div>;
}
