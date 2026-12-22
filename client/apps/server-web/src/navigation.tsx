import { useState } from "react";
import { AppearanceControls } from "@volt/web-ui";
import { Link, useLocation } from "react-router-dom";
import type { AuthSnapshot, ConnectionSnapshot } from "@volt/web-foundation";
import { isAdmin, canManageLibrary, canManageUsers, canReadOperations } from "./permissions";
import chargedPlay from "../../../../resources/brand/volt-mark.svg";

type Props = {
  auth: AuthSnapshot;
  onSignOut: () => void;
  connection?: ConnectionSnapshot;
  server?: { name: string; version: string } | null;
  updateAvailable?: boolean;
};

export function AdminNavigation({ auth, onSignOut, connection, server, updateAvailable }: Props) {
  const location = useLocation();
  const [menuOpen, setMenuOpen] = useState(false);
  const monitoring = canReadOperations(auth);
  const people = canManageUsers(auth);
  const links = [
    { to: "/admin/operations", label: "Overview", allowed: monitoring },
    { to: "/admin/watching", label: "Watching now", allowed: monitoring },
    { to: "/admin/users/history", label: "Users & history", allowed: people },
    { to: "/admin/users", label: "Manage users", allowed: people },
    { to: "/admin/clients", label: "Devices", allowed: people },
    { to: "/admin/library", label: "Libraries", allowed: canManageLibrary(auth) },
    { to: "/admin/hardware-acceleration", label: "Playback & encoding", allowed: monitoring },
    { to: "/admin/tv-guide", label: "Live TV & DVR", allowed: isAdmin(auth) },
    { to: "/admin/kodi", label: "Kodi add-ons", allowed: isAdmin(auth) },
    { to: "/admin/account", label: "My account", allowed: true },
    { to: "/admin/audit", label: "Activity log", allowed: monitoring },
    { to: "/admin/about", label: "About & updates", allowed: monitoring, badge: updateAvailable ? "Update" : undefined },
  ];
  const currentPath = location.pathname.replace(/\/$/, "");
  const state = connection?.state ?? "restoring";
  const status = state === "ready" ? "Connected" : state === "restoring" ? "Connecting…" : "Connection interrupted";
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
      <nav className="nav-list" aria-label="Server navigation">
        {links.filter(link => link.allowed).map(link =>
          <Link key={link.to} to={link.to} onClick={() => setMenuOpen(false)} aria-current={currentPath === link.to ? "page" : undefined}
            className={currentPath === link.to ? "nav-link current" : "nav-link"}>{link.label}{link.badge && <> <span className="nav-badge">{link.badge}</span></>}</Link>
        )}
      </nav>
      <div className="admin-rail-footer">
        <a className="admin-browse-link" href="/player/">← Back to Volt</a>
        <details className="admin-appearance"><summary>Appearance</summary><AppearanceControls /></details>
        <button className="secondary-button secondary-button--sidebar" onClick={onSignOut} type="button">Sign out</button>
        <div className="admin-server-state" title={connection?.last_error ?? status} role="status">
          <strong><i data-online={state === "ready"} />{server?.name || "Volt server"}</strong>
          <small>{server?.version && `v${server.version} · `}{status}</small>
          {connection?.last_error && <small>{connection.last_error}</small>}
        </div>
      </div>
    </div>
  </aside>;
}
