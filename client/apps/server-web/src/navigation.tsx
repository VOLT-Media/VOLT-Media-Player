import { useState } from "react";
import { AppearanceControls } from "@volt/web-ui";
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
};

export type AdminPageLink = { to: string; label: string; allowed: (auth: AuthSnapshot) => boolean };

/**
 * The menu. To add a page, put one line in the group it belongs to and one
 * Route in app.tsx. Groups with nothing the account may open are left out.
 */
export const adminSections: Array<{ label: string; pages: AdminPageLink[] }> = [
  { label: "Home", pages: [
    { to: "/admin/operations", label: "Dashboard", allowed: canReadOperations },
    { to: "/admin/statistics", label: "Statistics", allowed: canReadOperations },
  ] },
  { label: "Activity", pages: [
    { to: "/admin/watching", label: "Watching now", allowed: canReadOperations },
    { to: "/admin/users/history", label: "Watch history", allowed: canManageUsers },
    { to: "/admin/audit", label: "Activity log", allowed: canReadOperations },
  ] },
  { label: "Media", pages: [
    { to: "/admin/library", label: "Libraries", allowed: canManageLibrary },
    { to: "/admin/titles", label: "Titles & artwork", allowed: canManageLibrary },
    { to: "/admin/tv-guide", label: "Live TV & DVR", allowed: isAdmin },
    { to: "/admin/kodi", label: "Kodi add-ons", allowed: isAdmin },
  ] },
  { label: "People", pages: [
    { to: "/admin/users", label: "Users", allowed: canManageUsers },
    { to: "/admin/clients", label: "Devices", allowed: canManageUsers },
    { to: "/admin/single-sign-on", label: "Single sign-on", allowed: isAdmin },
  ] },
  { label: "Server", pages: [
    { to: "/admin/settings", label: "General", allowed: isAdmin },
    { to: "/admin/hardware-acceleration", label: "Playback & encoding", allowed: canReadOperations },
    { to: "/admin/remote-access", label: "Remote access", allowed: isAdmin },
    { to: "/admin/webhooks", label: "Webhooks", allowed: isAdmin },
    { to: "/admin/trakt", label: "Trakt", allowed: isAdmin },
    { to: "/admin/tasks", label: "Tasks", allowed: canReadOperations },
    { to: "/admin/backups", label: "Backups", allowed: canManageBackups },
    { to: "/admin/about", label: "About & updates", allowed: canReadOperations },
  ] },
];

export function AdminNavigation({ auth, onSignOut, signOutError, connection, server, updateAvailable }: Props) {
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
    <a className="admin-brand" href="/player/" aria-label="Volt player">
      <img className="charged-play" src={chargedPlay} alt="" />
      <span><strong>VOLT</strong><small>Server admin</small></span>
    </a>
    <button className="admin-menu-toggle" id="admin-menu-toggle" aria-controls="admin-rail-content" aria-expanded={menuOpen}
      onClick={() => setMenuOpen(!menuOpen)}>{menuOpen ? "Close menu" : "Menu"}</button>
    <div className="admin-rail-content" id="admin-rail-content">
      <ServerSwitcher connection={connection} server={server} manage={isAdmin(auth)} />
      <nav className="nav-groups" aria-label="Server navigation">
        {adminSections.map(section => {
          const pages = section.pages.filter(page => page.allowed(auth));
          if (!pages.length) return null;
          const id = `nav-${section.label.toLowerCase()}`;
          return <div className="nav-group" role="group" aria-labelledby={id} key={section.label}>
            <h2 className="nav-group-label" id={id}>{section.label}</h2>
            {pages.map(page => pageLink(page.to, page.label, page.to === "/admin/about" && updateAvailable ? "Update" : undefined))}
          </div>;
        })}
        <div className="nav-group nav-group--account">{pageLink("/admin/account", "My account")}</div>
      </nav>
      <div className="admin-rail-footer">
        <a className="admin-browse-link" href="/player/">← Back to Volt</a>
        <details className="admin-appearance"><summary>Appearance</summary><AppearanceControls /></details>
        <button className="secondary-button secondary-button--sidebar" onClick={onSignOut} type="button">Sign out</button>
        {signOutError && <small className="admin-connection-error" role="alert">{signOutError}</small>}
        {connection?.last_error && <small className="admin-connection-error" role="status">{connection.last_error}</small>}
      </div>
    </div>
  </aside>;
}
