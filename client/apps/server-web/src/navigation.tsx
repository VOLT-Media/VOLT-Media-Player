import { msg, t } from "@volt/web-foundation";
import { useState } from "react";
import { AppearanceControls, pluginPageRoute, type OpenablePluginPage } from "@volt/web-ui";
import { Link, useLocation } from "react-router-dom";
import type { AuthSnapshot, ConnectionSnapshot } from "@volt/web-foundation";
import { isAdmin, canManageBackups, canManageLibrary, canManageUsers, canReadOperations } from "./permissions";
import { ServerSwitcher } from "./server-switcher";
import chargedPlay from "../../../../resources/brand/volt-mark.svg";

type Props = {
  auth: AuthSnapshot;
  onSignOut: () => void;
  signOutError?: string | null;
  connection?: ConnectionSnapshot;
  server?: { name: string; version: string } | null;
  updateAvailable?: boolean;
  /** Pages that plugins add. */
  pluginPages?: OpenablePluginPage[];
};

export type AdminPageLink = { to: string; label: string; allowed: (auth: AuthSnapshot) => boolean };

/**
 * The menu. To add a page, put one line in the group it belongs to and one
 * Route in app.tsx. Groups with nothing the account may open are left out.
 */
export const adminSections: Array<{ label: string; pages: AdminPageLink[] }> = [
  { label: msg("Home"), pages: [
    { to: "/admin/operations", label: msg("Dashboard"), allowed: canReadOperations },
    { to: "/admin/statistics", label: msg("Statistics"), allowed: canReadOperations },
  ] },
  { label: msg("Activity"), pages: [
    { to: "/admin/watching", label: msg("Watching now"), allowed: canReadOperations },
    { to: "/admin/users/history", label: msg("Watch history"), allowed: canManageUsers },
    { to: "/admin/audit", label: msg("Activity log"), allowed: canReadOperations },
  ] },
  { label: msg("Media"), pages: [
    { to: "/admin/library", label: msg("Libraries"), allowed: canManageLibrary },
    { to: "/admin/titles", label: msg("Titles & artwork"), allowed: canManageLibrary },
    { to: "/admin/tv-guide", label: msg("Live TV & DVR"), allowed: isAdmin },
    { to: "/admin/kodi", label: msg("Kodi add-ons"), allowed: isAdmin },
  ] },
  { label: msg("People"), pages: [
    { to: "/admin/users", label: msg("Users"), allowed: canManageUsers },
    { to: "/admin/clients", label: msg("Devices"), allowed: canManageUsers },
    { to: "/admin/single-sign-on", label: msg("Single sign-on"), allowed: isAdmin },
  ] },
  { label: msg("Server"), pages: [
    { to: "/admin/settings", label: msg("General"), allowed: isAdmin },
    { to: "/admin/hardware-acceleration", label: msg("Playback & encoding"), allowed: canReadOperations },
    { to: "/admin/remote-access", label: msg("Remote access"), allowed: isAdmin },
    { to: "/admin/plugins", label: msg("Plugins"), allowed: isAdmin },
    { to: "/admin/webhooks", label: msg("Webhooks"), allowed: isAdmin },
    { to: "/admin/trakt", label: "Trakt", allowed: isAdmin },
    { to: "/admin/tasks", label: msg("Tasks"), allowed: canReadOperations },
    { to: "/admin/backups", label: msg("Backups"), allowed: canManageBackups },
    { to: "/admin/about", label: msg("About & updates"), allowed: canReadOperations },
  ] },
];

export function AdminNavigation({ auth, onSignOut, signOutError, connection, server, updateAvailable, pluginPages = [] }: Props) {
  const location = useLocation();
  const [menuOpen, setMenuOpen] = useState(false);
  const currentPath = location.pathname.replace(/\/$/, "");
  const pageLink = (to: string, label: string, badge?: string) =>
    <Link key={to} to={to} onClick={() => setMenuOpen(false)} aria-current={currentPath === to ? "page" : undefined}
      className={currentPath === to ? "nav-link current" : "nav-link"}>{label}{badge && <> <span className="nav-badge">{badge}</span></>}</Link>;
  return <aside className="sidebar admin-rail" data-open={menuOpen} onKeyDown={event => {
    if (event.key === "Escape" && menuOpen) {
      setMenuOpen(false);
      document.getElementById("admin-menu-toggle")?.focus();
    }
  }}>
    <a className="admin-brand" href="/player/" aria-label={t("VOLT player")}>
      <img className="charged-play" src={chargedPlay} alt="" />
      <span><strong>VOLT</strong><small>{t("Server admin")}</small></span>
    </a>
    <button className="admin-menu-toggle" id="admin-menu-toggle" aria-controls="admin-rail-content" aria-expanded={menuOpen}
      onClick={() => setMenuOpen(!menuOpen)}>{menuOpen ? t("Close menu") : t("Menu")}</button>
    <div className="admin-rail-content" id="admin-rail-content">
      <ServerSwitcher connection={connection} server={server} manage={isAdmin(auth)} />
      <nav className="nav-groups" aria-label={t("Server navigation")}>
        {adminSections.map(section => {
          const pages = section.pages.filter(page => page.allowed(auth));
          if (!pages.length) return null;
          const id = `nav-${section.label.toLowerCase()}`;
          return <div className="nav-group" role="group" aria-labelledby={id} key={section.label}>
            <h2 className="nav-group-label" id={id}>{t(section.label)}</h2>
            {pages.map(page => pageLink(page.to, t(page.label), page.to === "/admin/about" && updateAvailable ? t("Update##badge") : undefined))}
          </div>;
        })}
        {pluginPages.length > 0 && <div className="nav-group" role="group" aria-labelledby="nav-plugins">
          <h2 className="nav-group-label" id="nav-plugins">{t("Plugins")}</h2>
          {pluginPages.map(page => pageLink(pluginPageRoute("admin", page.plugin, page.page), page.title))}
        </div>}
        <div className="nav-group nav-group--account">{pageLink("/admin/account", t("My account"))}</div>
      </nav>
      <div className="admin-rail-footer">
        <a className="admin-browse-link" href="/player/">{t("← Back to VOLT")}</a>
        <details className="admin-appearance"><summary>{t("Appearance")}</summary><AppearanceControls /></details>
        <button className="secondary-button secondary-button--sidebar" onClick={onSignOut} type="button">{t("Sign out")}</button>
        {signOutError && <small className="admin-connection-error" role="alert">{signOutError}</small>}
        {connection?.last_error && <small className="admin-connection-error" role="status">{connection.last_error}</small>}
      </div>
    </div>
  </aside>;
}
