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
    ? "Alerts on this device need a secure (https) address. The server’s owner can set one up under Remote access. Notifications still appear in VOLT."
    : "This browser can’t show alerts while VOLT is closed. Notifications still appear in VOLT, and the VOLT phone app can show them."}</p>;

  async function run(work: () => Promise<unknown>, done: string | null, fallback: string) {
    setBusy(true); setMessage(null);
    try { await work(); if (done) setMessage({ text: done }); }
    catch (reason) { setMessage({ text: problem(reason, fallback), error: true }); }
    finally { await refresh(); setBusy(false); }
  }
  const on = alerts.state === "on";
  return <>
    <label className="settings-row">Alerts on this device
      <input role="switch" type="checkbox" checked={on} disabled={busy || alerts.state === "blocked"} onChange={() => void run(
        () => on ? turnOffDeviceAlerts(token()) : turnOnDeviceAlerts(token(), inbox), null,
        on ? "Alerts couldn’t be turned off. Try again." : "Alerts couldn’t be turned on. Check this device’s connection to the internet and try again.")} /></label>
    {alerts.state === "blocked" ? <p className="settings-note">Notifications are blocked for VOLT. Allow them in {alerts.kind === "app" ? "this device’s settings" : "your browser’s settings for this site"}, then come back here.</p> : null}
    {on && alerts.kind === "browser" ? <div className="settings-row">Check that alerts arrive
      <button type="button" className="secondary-button" disabled={busy} onClick={() => void run(() => testBrowser(token()), "Sent. It should appear in a few seconds.", "The test couldn’t be sent.")}>Send a test</button></div> : null}
    {on && alerts.kind === "app" ? <p className="settings-note">The app looks for news every now and then, so an alert can take a while to arrive.</p> : null}
    {message ? <p className="settings-note" role={message.error ? "alert" : "status"}>{message.text}</p> : null}
  </>;
}

/** What someone is told about, and whether this device tells them. */
export function NotificationSettings() {
  const state = useInbox();
  const [error, setError] = useState("");
  if (!state?.inbox) return <div className="settings-group"><p className="settings-note" role="status">{state?.failed ? "Notification settings couldn’t be loaded." : "Loading…"}
    {state?.failed ? <> <button type="button" className="text-button" onClick={() => void state.refresh()}>Try again</button></> : null}</p></div>;
  const { inbox, token, change, refresh } = state;
  async function save(update: Partial<NotificationPreferences>) {
    const preferences = { ...inbox.preferences, ...update };
    setError("");
    change(current => ({ ...current, preferences }));
    try { await savePreferences(token(), preferences); }
    catch (reason) { setError(problem(reason, "That couldn’t be saved. Try again.")); await refresh(); }
  }
  const toggle = (label: string, name: "newMovies" | "recordings" | "requests" | "serverProblems") =>
    <label className="settings-row">{label}<input role="switch" type="checkbox" checked={inbox.preferences[name]}
      onChange={event => void save({ [name]: event.currentTarget.checked })} /></label>;
  return <div className="settings-group notification-settings">
    <label className="settings-row">New episodes
      <select value={inbox.preferences.newEpisodes} onChange={event => void save({ newEpisodes: event.currentTarget.value as NotificationPreferences["newEpisodes"] })}>
        <option value="following">Shows I watch or follow</option>
        <option value="all">Every show</option>
        <option value="off">Off</option>
      </select></label>
    {toggle("New movies", "newMovies")}
    {toggle("My recordings", "recordings")}
    {toggle("Requests", "requests")}
    {inbox.hearsServerProblems ? toggle("Server problems", "serverProblems") : null}
    {isTelevision(navigator.userAgent) ? null : <DeviceAlertsSettings />}
    {error ? <p className="settings-note" role="alert">{error}</p> : null}
  </div>;
}
