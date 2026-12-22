import { locale, t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { Link, Navigate, useParams } from "react-router-dom";
import { BrowseArtwork, BrowseIcon } from "../browse";
import { isTelevision } from "../device";
import type { VoltRuntimeLike } from "../runtime/module";
import { loadPlayerPage, markRead, NotificationsError, removeNotifications, type InboxNotification } from "./api";
import { useInbox } from "./inbox";
import "./notifications.css";

export const NOTIFICATIONS_ROUTE = "/player/notifications";
export const OPEN_ROUTE = "/player/open/:itemRef";

/** The bell in the top bar. */
export function NotificationsBell() {
  const unread = useInbox()?.unread ?? 0;
  const label = unread ? t("Notifications, {unread} unread", { unread }) : t("Notifications");
  return <Link className="notifications-bell" to={NOTIFICATIONS_ROUTE} aria-label={label} title={t("Notifications")}>
    <BrowseIcon name="bell" />{unread ? <span className="notifications-count" aria-hidden="true">{unread > 99 ? "99+" : unread}</span> : null}
  </Link>;
}

export function timeAgo(then: number, now = Date.now()) {
  const minutes = Math.floor((now - then) / 60_000);
  if (minutes < 1) return t("Just now");
  if (minutes < 60) return t("{minutes} min ago", { minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return hours === 1 ? t("1 hour ago") : t("{hours} hours ago", { hours });
  const days = Math.floor(hours / 24);
  if (days < 7) return days === 1 ? t("Yesterday") : t("{days} days ago", { days });
  return new Date(then).toLocaleDateString(locale(), { day: "numeric", month: "short", year: "numeric" });
}

function Entry({ notification, first, onOpen, onRemove }: {
  notification: InboxNotification; first: boolean; onOpen: () => void; onRemove: () => void;
}) {
  const content = <>
    <span className="notification-picture" aria-hidden="true">{notification.posterUrl
      ? <BrowseArtwork url={notification.posterUrl} title={notification.title} />
      : <BrowseIcon name={notification.kind === "server_problem" ? "server" : notification.kind === "recording" ? "live" : "bell"} />}</span>
    <span className="notification-text">
      <strong>{notification.read ? null : <span className="sr-only">{t("Unread:")} </span>}{notification.title}</strong>
      {notification.body ? <span>{notification.body}</span> : null}
      <small>{timeAgo(notification.updatedAtMs)}</small>
    </span>
  </>;
  // A TV remote starts on the newest notification rather than on "Clear all".
  const primary = first || undefined;
  const admin = notification.link.startsWith("/admin/");
  return <li className="notification" data-unread={!notification.read || undefined}>
    {!admin ? <Link to={notification.link} data-browse-primary={primary} onClick={onOpen}>{content}</Link>
      // Server settings are not available on a TV.
      : isTelevision(navigator.userAgent) ? <button type="button" className="notification-plain" data-browse-primary={primary} onClick={onOpen}>{content}</button>
        : <a href={notification.link} data-browse-primary={primary} onClick={onOpen}>{content}</a>}
    <button type="button" className="notification-remove" aria-label={t("Remove: {title}", { title: notification.title })} title={t("Remove")} onClick={onRemove}>×</button>
  </li>;
}

export function NotificationsPage() {
  const state = useInbox();
  const [error, setError] = useState("");
  const refresh = state?.refresh;
  useEffect(() => { void refresh?.(); }, [refresh]);
  if (!state) return null;
  const { inbox, unread, failed, token, change } = state;
  const notifications = inbox?.notifications ?? [];

  async function save(work: Promise<unknown>) {
    setError("");
    try { await work; } catch (reason) {
      setError(reason instanceof NotificationsError ? reason.message : t("The server didn’t answer. Try again."));
      await refresh?.();
    }
  }
  const read = (id?: string) => {
    change(current => ({ ...current, notifications: current.notifications.map(item => !id || item.id === id ? { ...item, read: true } : item) }));
    void save(markRead(token(), id));
  };
  const remove = (id?: string) => {
    change(current => ({ ...current, notifications: id ? current.notifications.filter(item => item.id !== id) : [] }));
    void save(removeNotifications(token(), id));
  };

  return <section className="notifications-page">
    <header><h1>{t("Notifications")}</h1>
      <div>
        {unread ? <button type="button" className="secondary-button" onClick={() => read()}>{t("Mark all as read")}</button> : null}
        {notifications.length ? <button type="button" className="secondary-button" onClick={() => remove()}>{t("Clear all")}</button> : null}
        <Link className="secondary-button" to="/player/settings#notifications">{t("Settings")}</Link>
      </div>
    </header>
    {error ? <p className="error-card" role="alert">{error}</p> : null}
    {notifications.length ? <ul>{notifications.map((notification, index) => <Entry key={notification.id} notification={notification} first={index === 0}
      onOpen={() => { if (!notification.read) read(notification.id); }} onRemove={() => remove(notification.id)} />)}</ul>
      : inbox ? <div className="notifications-empty"><BrowseIcon name="bell" /><h2>{t("You’re all caught up")}</h2>
        <p>{t("New episodes of shows you watch and your finished recordings will appear here.")}</p></div>
        : failed ? <p className="error-card" role="alert">{t("Notifications couldn’t be loaded.")} <button type="button" className="text-button" onClick={() => void refresh?.()}>{t("Try again")}</button></p>
          : <p role="status">{t("Loading notifications…")}</p>}
  </section>;
}

/** Finds the page of a title an alert is about. Its address can change, its id can't. */
export function OpenTitlePage({ runtime }: { runtime: VoltRuntimeLike }) {
  const { itemRef = "" } = useParams();
  const [result, setResult] = useState<{ itemRef: string; path?: string; error?: string } | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    setResult(null);
    loadPlayerPage(runtime.authSnapshot().access_token ?? "", itemRef)
      .then(path => { if (active) setResult({ itemRef, path }); })
      .catch(reason => {
        const missing = reason instanceof NotificationsError && reason.status === 404;
        if (active) setResult({ itemRef, error: missing ? t("This title is no longer in your library.") : t("The title couldn’t be opened.") });
      });
    return () => { active = false; };
  }, [runtime, itemRef, attempt]);
  if (result?.path) return <Navigate to={result.path} replace />;
  return result?.error ? <section className="notifications-empty"><h1>{result.error}</h1>
    <p><button type="button" className="secondary-button" onClick={() => setAttempt(value => value + 1)}>{t("Try again")}</button> <Link className="secondary-button" to={NOTIFICATIONS_ROUTE}>{t("Notifications")}</Link></p></section>
    : <p role="status">{t("Opening…")}</p>;
}
