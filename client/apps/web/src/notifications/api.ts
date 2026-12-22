import { t } from "@volt/web-foundation";
/** The server's notifications API. */

export type NotificationKind = "new_episodes" | "new_movies" | "recording" | "server_problem" | "plugin";

export type InboxNotification = {
  id: string;
  kind: NotificationKind;
  title: string;
  body: string;
  link: string;
  updatedAtMs: number;
  read: boolean;
  posterUrl: string | null;
};

export type NotificationPreferences = {
  newEpisodes: "off" | "following" | "all";
  newMovies: boolean;
  recordings: boolean;
  serverProblems: boolean;
  /** Messages from plugins the owner installed. */
  plugins: boolean;
};

export type Inbox = {
  notifications: InboxNotification[];
  preferences: NotificationPreferences;
  /** Only people who can see how the server is doing hear about its problems. */
  hearsServerProblems: boolean;
  hearsPlugins: boolean;
  pushPublicKey: string;
  /** Whether alerts for this sign-in go to this browser, or to the VOLT app on this device. */
  browserRegistered: boolean;
  appRegistered: boolean;
};

const ROOT = "/api/volt/notifications";

export class NotificationsError extends Error {
  constructor(message: string, readonly status: number) { super(message); }
}

async function request(path: string, token: string, body?: unknown): Promise<unknown> {
  const response = await fetch(path, {
    method: body === undefined ? "GET" : "POST",
    credentials: "same-origin",
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { "content-type": "application/json" }) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const answer: unknown = response.status === 204 ? null : await response.json().catch(() => null);
  if (!response.ok) {
    const message = (answer as { error?: unknown } | null)?.error;
    throw new NotificationsError(typeof message === "string" ? message : t("The server didn’t answer. Try again."), response.status);
  }
  return answer;
}

export async function loadInbox(token: string): Promise<Inbox> {
  const inbox = await request(ROOT, token) as Inbox | null;
  if (!Array.isArray(inbox?.notifications)) throw new NotificationsError(t("The server didn’t answer. Try again."), 0);
  return inbox;
}

/** Without an id, every notification. */
export const markRead = (token: string, id?: string) => request(`${ROOT}/read`, token, { id });
export const removeNotifications = (token: string, id?: string) => request(`${ROOT}/remove`, token, { id });
export const savePreferences = (token: string, preferences: NotificationPreferences) => request(`${ROOT}/preferences`, token, preferences);

export const loadSeriesAlerts = (token: string, seriesId: string) =>
  request(`${ROOT}/series/${encodeURIComponent(seriesId)}`, token) as Promise<{ following: boolean; chosen: boolean }>;
export const followSeries = (token: string, seriesId: string, following: boolean) =>
  request(`${ROOT}/series/${encodeURIComponent(seriesId)}`, token, { following });

export const registerBrowser = (token: string, subscription: PushSubscriptionJSON) => request(`${ROOT}/browser`, token, subscription);
export const removeBrowser = (token: string) => request(`${ROOT}/browser/remove`, token, {});
export const testBrowser = (token: string) => request(`${ROOT}/browser/test`, token, {});

export const registerApp = async (token: string) => (await request(`${ROOT}/app`, token, {}) as { token: string }).token;
export const removeApp = (token: string) => request(`${ROOT}/app/remove`, token, {});

export const loadPlayerPage = async (token: string, itemRef: string) =>
  (await request(`/api/volt/player-page/${encodeURIComponent(itemRef)}`, token) as { path: string }).path;
