import { browserPlatform, isTelevision } from "../device";
import { browserDeviceId, locale, msg, normalizeAuthSnapshot, normalizeFromUnknown, t, type DeviceRegistration } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "../runtime/module";

// Browser-side models for the client authorisation contract in
// docs/accounts-and-client-authorization.md. Field names follow the server
// wire format (camelCase) because the wasm runtime passes them through.

export type HandshakeAuthorization = "required" | "pending" | "approved" | "denied";

export type ServerHandshake = {
  product: string;
  protocol: number;
  clientAuthorization: HandshakeAuthorization;
  ownerSetupRequired: boolean | null;
  serverId?: string | null;
  serverName?: string | null;
  serverVersion?: string | null;
};

export type ClientAuthorizationState = "PENDING" | "APPROVED" | "DENIED" | "REVOKED";

export type ClientAuthorizationRequest = {
  state: ClientAuthorizationState;
  pairingCode?: string | null;
  clientToken?: string | null;
  pollAfterSeconds?: number;
  /** Added by the runtime: 3 s backing off to 15 s. */
  nextPollDelayMs?: number;
};

export type ServerIdentity = {
  id: string;
  name: string;
  version: string;
  ownerSetupRequired: boolean;
  accountCreationAllowed: boolean;
};

export type SavedAccount = {
  serverId: string;
  userId: string;
  username: string;
  displayName: string;
  avatarUrl?: string | null;
  lastUsedAtMs: number;
  signedIn: boolean;
};

export const CLIENT_NOT_AUTHORIZED = "CLIENT_NOT_AUTHORIZED";
export const PASSWORD_MIN_LENGTH = 8;
/** Used when the server does not (yet) report an id for itself. */
export const LOCAL_SERVER_ID = "local";

const ACTIVE_ACCOUNT_KEY = "volt.browser.active_account";

function storage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

/** Stable per-browser device identity, so the server can authorise this
 * browser (and not every browser) when an admin approves it. */
export function browserClientDevice(): DeviceRegistration {
  const clientDeviceId = browserDeviceId();
  return { clientDeviceId, name: browserDeviceName(), platform: browserPlatform(typeof navigator === "undefined" ? "" : navigator.userAgent) };
}

function browserDeviceName(): string {
  const agent = typeof navigator === "undefined" ? "" : navigator.userAgent;
  if (isTelevision(agent)) return /web0s/i.test(agent) ? "Volt on LG TV" : /tizen/i.test(agent) ? "Volt on Samsung TV" : "Volt on TV";
  const mobile = /iPad/.test(agent) ? "iPad" : /iPhone/.test(agent) ? "iPhone" : /Android/.test(agent) ? "Android" : null;
  if (mobile) return `Volt on ${mobile}`;
  const browser = /Edg\//.test(agent)
    ? "Edge"
    : /Firefox\//.test(agent)
      ? "Firefox"
      : /Chrome\//.test(agent)
        ? "Chrome"
        : /Safari\//.test(agent)
          ? "Safari"
          : null;
  return browser ? `Volt on ${browser}` : "Volt Browser";
}

export type ActiveAccount = { serverId: string; userId: string };

export function readActiveAccount(): ActiveAccount | null {
  try {
    const raw = storage()?.getItem(ACTIVE_ACCOUNT_KEY);
    const parsed = raw ? (JSON.parse(raw) as Partial<ActiveAccount>) : null;
    return parsed?.serverId && parsed.userId
      ? { serverId: parsed.serverId, userId: parsed.userId }
      : null;
  } catch {
    return null;
  }
}

export function writeActiveAccount(account: ActiveAccount | null): void {
  try {
    const store = storage();
    if (account) store?.setItem(ACTIVE_ACCOUNT_KEY, JSON.stringify(account));
    else store?.removeItem(ACTIVE_ACCOUNT_KEY);
  } catch {
    // The active account is a browser hint. The runtime owns the session.
  }
}

/** Adds the account that just signed in to this browser's account picker. */
export async function rememberSignedInAccount(runtime: VoltRuntimeLike, serverId: string): Promise<void> {
  const snapshot = normalizeAuthSnapshot(runtime.authSnapshot());
  const profile = snapshot.viewer?.profile;
  if (!snapshot.is_authenticated || !profile) {
    throw new Error("Browser session did not reach an authenticated state.");
  }
  const account: SavedAccount = {
    serverId,
    userId: profile.id,
    username: profile.username,
    displayName: profile.display_name,
    avatarUrl: null,
    lastUsedAtMs: 0,
    signedIn: true,
  };
  try {
    await runtime.rememberAccount?.(account);
  } catch (caught) {
    console.warn("Failed to remember browser account", caught);
  }
  writeActiveAccount({ serverId, userId: profile.id });
}

/** The same, for sign-ins that don't know this server's id yet. */
export async function rememberOnThisServer(runtime: VoltRuntimeLike): Promise<void> {
  let serverId = LOCAL_SERVER_ID;
  try {
    serverId = parseServerIdentity(await runtime.loadServerIdentity?.())?.id ?? LOCAL_SERVER_ID;
  } catch {
    // The account still works; the picker files it under this server's address.
  }
  await rememberSignedInAccount(runtime, serverId);
}

export function isClientNotAuthorized(error: unknown): boolean {
  if (!error) return false;
  const code = (error as { code?: unknown }).code;
  return code === CLIENT_NOT_AUTHORIZED || String(error).includes(CLIENT_NOT_AUTHORIZED);
}

const FRIENDLY_ERRORS: Record<string, string> = {
  ACCOUNT_CREATION_DISABLED: msg("This server doesn't allow new accounts. Ask the owner to create one for you."),
  INVALID_USERNAME: msg("Usernames need 1–64 characters and no control characters."),
  USERNAME_TAKEN: msg("That username is already taken."),
  PASSWORD_TOO_SHORT: msg("Passwords need at least {count} characters."),
  CLIENT_STATE_CONFLICT: msg("This browser's approval changed on the server. Try again."),
  ACCOUNT_LINK_UNAVAILABLE: msg("This link has expired or was already used. Ask for a new one."),
  DEVICE_BLOCKED: msg("The server owner has blocked this browser. Ask them to allow it first."),
  CLIENT_NOT_AUTHORIZED: msg("This browser isn't approved on the server yet."),
};

/** Human wording for the server's `extensions.code` values. */
export function errorMessage(error: unknown): string {
  const code = (error as { code?: unknown } | null)?.code;
  if (typeof code === "string" && FRIENDLY_ERRORS[code]) return t(FRIENDLY_ERRORS[code]!, { count: PASSWORD_MIN_LENGTH });
  if (/invalid username or password/i.test(String(error))) return t("That username and password don't match. Check both and try again.");
  if (/invalid current password/i.test(String(error))) return t("That isn't your current password.");
  if (error instanceof Error) return error.message;
  return String(error);
}

export function parseHandshake(value: unknown): ServerHandshake | null {
  const handshake = normalizeFromUnknown<Partial<ServerHandshake> | null>(value);
  if (!handshake || handshake.product !== "volt" || !handshake.clientAuthorization) return null;
  return {
    product: "volt",
    protocol: handshake.protocol ?? 1,
    clientAuthorization: handshake.clientAuthorization,
    ownerSetupRequired: handshake.ownerSetupRequired ?? null,
    serverId: handshake.serverId ?? null,
    serverName: handshake.serverName ?? null,
    serverVersion: handshake.serverVersion ?? null,
  };
}

export function parseAuthorizationRequest(value: unknown): ClientAuthorizationRequest | null {
  const raw = normalizeFromUnknown<Record<string, unknown> | null>(value);
  const request = (raw?.requestClientAuthorization ??
    raw?.clientAuthorizationStatus ??
    raw) as Partial<ClientAuthorizationRequest> | null;
  return request?.state ? (request as ClientAuthorizationRequest) : null;
}

export function parseServerIdentity(value: unknown): ServerIdentity | null {
  const raw = normalizeFromUnknown<{ serverIdentity?: ServerIdentity } | null>(value);
  return raw?.serverIdentity ?? null;
}

export function parseSavedAccounts(value: unknown): SavedAccount[] {
  const accounts = normalizeFromUnknown<SavedAccount[] | null>(value);
  return Array.isArray(accounts) ? accounts.filter((account) => account?.userId) : [];
}

/** Mirror of the core `poll_delay`, for runtimes that do not supply
 * `nextPollDelayMs`: 3 s growing by half per attempt, capped at 15 s. */
export function pollDelayMs(attempt: number, serverHintSeconds?: number | null): number {
  let backoff = 3000;
  for (let index = 0; index < Math.min(attempt, 16); index += 1) {
    backoff = Math.min(Math.floor((backoff * 3) / 2), 15_000);
  }
  return Math.min(Math.max(backoff, (serverHintSeconds ?? 0) * 1000, 3000), 15_000);
}

export function initials(name: string | null | undefined): string {
  const parts = (name ?? "").trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  const letters = parts.length === 1 ? parts[0]!.slice(0, 2) : parts[0]![0]! + parts[parts.length - 1]![0]!;
  return letters.toUpperCase();
}

export function lastUsedLabel(lastUsedAtMs: number, nowMs: number = Date.now()): string {
  if (!lastUsedAtMs) return t("Not used yet");
  const minutes = Math.floor(Math.max(0, nowMs - lastUsedAtMs) / 60_000);
  if (minutes < 1) return t("Used just now");
  if (minutes < 60) return t("Used {count} min ago", { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t("Used {count} h ago", { count: hours });
  const days = Math.floor(hours / 24);
  if (days === 1) return t("Used yesterday");
  if (days < 30) return t("Used {count} days ago", { count: days });
  return t("Used {date}", { date: new Date(lastUsedAtMs).toLocaleDateString(locale()) });
}

export type PasswordStrength = { score: 0 | 1 | 2 | 3; label: string };

export function passwordStrength(password: string): PasswordStrength {
  if (password.length < PASSWORD_MIN_LENGTH) {
    return { score: 0, label: t("At least {count} characters", { count: PASSWORD_MIN_LENGTH }) };
  }
  const classes = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z0-9]/].filter((pattern) => pattern.test(password)).length;
  if (password.length >= 14 || (password.length >= 10 && classes >= 3)) return { score: 3, label: t("Strong") };
  if (password.length >= 10 || classes >= 3) return { score: 2, label: t("Good") };
  return { score: 1, label: t("Fair") };
}

export function passwordProblem(password: string, confirmation: string): string | null {
  if (password.length < PASSWORD_MIN_LENGTH) return t("Passwords need at least {count} characters.", { count: PASSWORD_MIN_LENGTH });
  if (password !== confirmation) return t("Passwords do not match.");
  return null;
}

/** Validation shared by owner setup, invites and account creation. */
export function validateNewAccount(input: {
  displayName: string;
  username: string;
  password: string;
  confirmPassword: string;
}): string | null {
  if (!input.displayName.trim()) return t("Display name is required.");
  if (!input.username.trim()) return t("Username is required.");
  if (/\s/.test(input.username.trim())) return t("Usernames cannot contain spaces.");
  return passwordProblem(input.password, input.confirmPassword);
}
