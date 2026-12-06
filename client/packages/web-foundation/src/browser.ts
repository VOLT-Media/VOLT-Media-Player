import type {
  AuthSnapshot,
  ConnectionSnapshot,
  PlayerShellSnapshot,
} from "./runtime-types";

export const STORAGE_SESSION_HINT_KEY = "volt.browser.session_hint";

export const DEFAULT_BROWSER_DEVICE = {
  clientDeviceId: "volt-web-browser",
  name: "Volt Browser",
  platform: "web",
} as const;

export const DEFAULT_AUTH: AuthSnapshot = {
  is_authenticated: false,
  viewer: null,
  access: { global: [], libraries: [], devices: [], sessions: [] },
  session: null,
  access_token: null,
  access_token_expires_at_ms: null,
};

export const DEFAULT_CONNECTION: ConnectionSnapshot = {
  state: "signed_out",
  last_error: null,
  invalidated_scopes: [],
};

export const DEFAULT_PLAYER_SHELL: PlayerShellSnapshot = {
  state: "unauthenticated",
};

export function resolveBrowserEndpoint(): string {
  return window.location.origin.replace(/\/$/, "");
}

export function normalizeAuthSnapshot(
  snapshot: Partial<AuthSnapshot> | null | undefined,
): AuthSnapshot {
  return {
    ...DEFAULT_AUTH,
    ...snapshot,
    access: {
      ...DEFAULT_AUTH.access,
      ...(snapshot?.access ?? {}),
      global: snapshot?.access?.global ?? DEFAULT_AUTH.access.global,
      libraries: snapshot?.access?.libraries ?? DEFAULT_AUTH.access.libraries,
      devices: snapshot?.access?.devices ?? DEFAULT_AUTH.access.devices,
      sessions: snapshot?.access?.sessions ?? DEFAULT_AUTH.access.sessions,
    },
  };
}

export function normalizeConnectionSnapshot(
  snapshot: Partial<ConnectionSnapshot> | null | undefined,
): ConnectionSnapshot {
  return {
    ...DEFAULT_CONNECTION,
    ...snapshot,
    invalidated_scopes:
      snapshot?.invalidated_scopes ?? DEFAULT_CONNECTION.invalidated_scopes,
  };
}

export function normalizePlayerShellSnapshot(
  snapshot: Partial<PlayerShellSnapshot> | null | undefined,
): PlayerShellSnapshot {
  return {
    ...DEFAULT_PLAYER_SHELL,
    ...snapshot,
  };
}

export function normalizeFromUnknown<T>(value: unknown): T {
  if (value instanceof Map) {
    return Object.fromEntries(
      Array.from(value.entries(), ([key, nested]) => [
        String(key),
        normalizeFromUnknown(nested),
      ]),
    ) as T;
  }
  if (Array.isArray(value)) {
    return value.map((entry) => normalizeFromUnknown(entry)) as T;
  }
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>).map(([key, nested]) => [
        key,
        normalizeFromUnknown(nested),
      ]),
    ) as T;
  }
  return value as T;
}
