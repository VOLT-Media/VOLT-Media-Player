import { AppearanceControls, LanguageControl } from "@volt/web-ui";
import { isTelevision } from "./device";
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { firstAllowedAdminRoute, PLAYER_SIGN_IN_ROUTE, type AuthSnapshot, msg, t } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";
import { AccountSettings } from "./auth/account-settings";
import { TraktSettings } from "./auth/trakt-settings";
import { NotificationSettings } from "./notifications/settings-section";
import { PlayerPreferencesSettings } from "./player/settings-section";
import { ChangeServerButton } from "./television-app";
import { initials, parseServerIdentity, type ServerIdentity } from "./auth/session";

const qualities = [["auto",msg("Auto")],["2160","4K"],["1080","1080p"],["720","720p"],["480","480p"]] as const;
export function initialQuality(profile?: string) {
  try {
    const stored = localStorage.getItem("volt.streamingQuality/" + profile);
    return qualities.find(([value]) => value === stored)?.[0] ?? "auto";
  } catch { return "auto"; }
}

export function SettingsPage({ runtime, auth }: { runtime: VoltRuntimeLike; auth: AuthSnapshot }) {
  const [quality,setQuality] = useState(() => initialQuality(auth.viewer?.profile.id));
  const [section,setSection] = useState(() => ({ "#notifications": "Notifications", "#account": "Account" })[window.location.hash] ?? "Playback");
  const [server, setServer] = useState<ServerIdentity | null>(null);
  const [loading, setLoading] = useState(true);
  const [attempt, setAttempt] = useState(0);
  const [autoplay, setAutoplay] = useState(() => runtime.playbackControllerSnapshot?.()?.autoplayNextEnabled ?? true);
  const [changingAutoplay, setChangingAutoplay] = useState(false);
  const [playbackError, setPlaybackError] = useState("");
  useEffect(() => {
    let active = true;
    setLoading(true);
    setServer(null);
    async function loadIdentity() {
      try {
        const result = await runtime.loadServerIdentity?.();
        if (active && result) setServer(parseServerIdentity(result));
      } catch {
        if (active) setServer(null);
      } finally {
        if (active) setLoading(false);
      }
    }
    void loadIdentity();
    return () => { active = false; };
  }, [runtime, attempt]);
  useEffect(() => { if (window.location.hash === "#notifications") document.getElementById("preferences-Notifications")?.scrollIntoView?.({ block: "start" }); }, []);
  const name = auth.viewer?.profile.display_name || auth.viewer?.profile.username || t("Account");
  const adminRoute = isTelevision(navigator.userAgent) ? null : firstAllowedAdminRoute(auth);
  return <section className="mobile-settings"><h1>{t("Settings")}</h1>
    <nav aria-label={t("Settings sections")} className="settings-sections">{[msg("Playback"),msg("Notifications"),msg("Language"),msg("Appearance"),msg("Account"),"Trakt",msg("Server"),msg("Your library")].map(name => <button key={name} aria-pressed={section === name} onClick={() => { setSection(name); document.getElementById("preferences-" + name.replace(" ","-"))?.scrollIntoView?.({block:"start"}); }}>{t(name)}</button>)}</nav>
    <div className="settings-content"><div id="preferences-Account" data-selected={section === "Account"} className="settings-profile"><span className="settings-avatar" aria-hidden="true">{initials(name)}</span><div><strong>{name}</strong><small>{auth.viewer?.profile.role === "admin" ? t("Administrator") : t("Member")}</small></div>
      <Link to={PLAYER_SIGN_IN_ROUTE} state={{ switchAccount: true, from: "/player/settings" }}>{t("Switch")}</Link>
      <Link to="/player/link">{t("Sign in a device")}</Link>
    </div>
    <section id="account-security" data-selected={section === "Account"} aria-label={t("Account")}><AccountSettings key={auth.viewer?.profile.id} runtime={runtime} auth={auth} /></section>
    <section id="preferences-Trakt" data-selected={section === "Trakt"} aria-labelledby="settings-trakt"><h2 id="settings-trakt">Trakt</h2><TraktSettings key={auth.viewer?.profile.id} accessToken={auth.access_token} /></section>
    <section id="preferences-Language" data-selected={section === "Language"} aria-labelledby="settings-language"><h2 id="settings-language">{t("Language")}</h2><div className="settings-group"><LanguageControl accessToken={auth.access_token} className="settings-row" noteClassName="settings-note" /></div></section>
    <section id="preferences-Appearance" data-selected={section === "Appearance"} aria-labelledby="settings-appearance"><h2 id="settings-appearance">{t("Appearance")}</h2><AppearanceControls /></section>
    <section id="preferences-Server" data-selected={section === "Server"} aria-labelledby="settings-server"><h2 id="settings-server">{t("Server")}</h2><dl className="settings-group">
      <div><dt>{server?.name ?? t("Volt server")}</dt><dd aria-live="polite">{loading ? t("Connecting…") : server ? <span className="server-online">{t("Connected")}</span> : t("Details unavailable")}</dd></div>
      <div><dt>{t("Address")}</dt><dd>{window.location.host}</dd></div>
      {server?.version && <div><dt>{t("Version")}</dt><dd>{server.version}</dd></div>}
    </dl>{!loading && !server && runtime.loadServerIdentity && <button type="button" className="text-button" onClick={() => setAttempt(value => value + 1)}>{t("Retry server details")}</button>}<ChangeServerButton />{adminRoute && <a className="settings-row" href={adminRoute}>{t("Manage server")} <span aria-hidden="true">›</span></a>}</section>
    <section id="preferences-Playback" data-selected={section === "Playback"} aria-labelledby="settings-playback"><h2 id="settings-playback">{t("Playback")}</h2><div className="settings-group">
      <label className="settings-row">{t("Autoplay next episode")}<input role="switch" type="checkbox" checked={autoplay} disabled={changingAutoplay} onChange={async event => {
        const enabled = event.currentTarget.checked;
        setChangingAutoplay(true); setPlaybackError("");
        try { await runtime.setAutoplayNextEnabled(enabled); setAutoplay(enabled); }
        catch { setPlaybackError(t("Autoplay could not be saved. Try again.")); }
        finally { setChangingAutoplay(false); }
      }} /></label>
      <fieldset className="stream-quality"><legend>{t("Streaming quality")}</legend><div>{qualities.map(([value,label]) =>
        <button type="button" key={value} aria-pressed={quality === value} onClick={() => {
          try { localStorage.setItem("volt.streamingQuality/" + auth.viewer?.profile.id,value); setQuality(value); setPlaybackError(""); }
          catch { setPlaybackError(t("The streaming quality could not be saved on this device.")); }
        }}>{t(label)}</button>)}</div></fieldset>
      {playbackError && <p role="alert">{playbackError}</p>}</div>
      <PlayerPreferencesSettings runtime={runtime} /></section>
    <section id="preferences-Notifications" data-selected={section === "Notifications"} aria-labelledby="settings-notifications"><h2 id="settings-notifications">{t("Notifications")}</h2><NotificationSettings /></section>
    <section id="preferences-Your-library" data-selected={section === "Your library"} aria-labelledby="settings-library"><h2 id="settings-library">{t("Your library")}</h2><div className="settings-group"><Link className="settings-row" to="/player/my-list">{t("My List")} <span aria-hidden="true">›</span></Link><Link className="settings-row" to="/player/collections">{t("Collections")} <span aria-hidden="true">›</span></Link><Link className="settings-row" to="/player/music">{t("Music")} <span aria-hidden="true">›</span></Link><Link className="settings-row" to="/player/books">{t("Books")} <span aria-hidden="true">›</span></Link></div></section>
  </div></section>;
}
