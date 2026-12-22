import {
  useCallback,
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Provider, useClient, type Client, type CombinedError } from "urql";

import {
  DEFAULT_AUTH,
  DEFAULT_CONNECTION,
  STORAGE_SESSION_HINT_KEY,
  normalizeAuthSnapshot,
  normalizeConnectionSnapshot,
  resolveBrowserEndpoint,
  type AuthSnapshot,
  type ConnectionSnapshot,
  type DeviceRegistration,
} from "@volt/web-foundation";

import { browserClientDevice, useClientAuthorization } from "./client-authorization";
import {
  BROWSER_SESSION_FIELDS,
  createVoltGraphqlClient,
  expectGraphqlResult,
  graphqlErrorMessage,
  isClientNotAuthorizedError,
  isUnauthenticatedError,
  type BrowserSessionPayload,
} from "./graphql";

type SessionContextValue = {
  endpoint: string;
  ready: boolean;
  auth: AuthSnapshot;
  connection: ConnectionSnapshot;
  applyBrowserSession: (payload: BrowserSessionPayload) => void;
  clearBrowserSession: (
    state?: ConnectionSnapshot["state"],
    message?: string | null,
  ) => void;
  consumeGraphqlError: (error: CombinedError | Error | null | undefined) => void;
  refreshBrowserSession: () => Promise<AuthSnapshot>;
  signOutBrowser: (sessionId?: string | null) => Promise<boolean>;
};

const SessionContext = createContext<SessionContextValue | null>(null);

const warnedUnknownRoles = new Set<string>();
const warnedUnknownAuthenticationMethods = new Set<string>();

function shouldRestoreBrowserSession(): boolean {
  try {
    return window.localStorage.getItem(STORAGE_SESSION_HINT_KEY) === "1";
  } catch {
    // The HTTP-only cookie may still be available when local storage is denied.
    return true;
  }
}

function updateBrowserSessionHint(signedIn: boolean): void {
  try {
    if (signedIn) {
      window.localStorage.setItem(STORAGE_SESSION_HINT_KEY, "1");
    } else {
      window.localStorage.removeItem(STORAGE_SESSION_HINT_KEY);
    }
  } catch {
    // The hint is optional. Browser auth still uses the cookie and in-memory token.
  }
}

function warnUnknownValueOnce(seen: Set<string>, value: string, message: string): void {
  const normalized = value.trim() === "" ? "<empty>" : value.trim().toUpperCase();
  if (seen.has(normalized)) {
    return;
  }
  seen.add(normalized);
  console.warn(message);
}

function roleFromGraphql(value: string): NonNullable<AuthSnapshot["viewer"]>["profile"]["role"] {
  switch (value.toUpperCase()) {
    case "ADMIN":
      return "admin";
    case "OPERATOR":
      return "operator";
    case "USER":
      return "user";
    default:
      warnUnknownValueOnce(
        warnedUnknownRoles,
        value,
        `Volt server-web received unknown viewer role "${value}" from GraphQL and is falling back to "anonymous".`,
      );
      return "anonymous";
  }
}

function authenticationMethodFromGraphql(
  value: string,
): NonNullable<AuthSnapshot["session"]>["authentication_method"] {
  switch (value.toUpperCase()) {
    case "LOCAL_PASSWORD":
      return "local_password";
    case "REFRESH_TOKEN":
      return "refresh_token";
    case "SYSTEM":
      return "system";
    default:
      warnUnknownValueOnce(
        warnedUnknownAuthenticationMethods,
        value,
        `Volt server-web received unknown authentication method "${value}" from GraphQL and is falling back to "session_token".`,
      );
      return "session_token";
  }
}

function toAuthSnapshot(payload: BrowserSessionPayload): AuthSnapshot {
  return normalizeAuthSnapshot({
    is_authenticated: true,
    viewer: {
      profile: {
        id: payload.viewer.id,
        username: payload.viewer.username,
        display_name: payload.viewer.displayName,
        role: roleFromGraphql(payload.viewer.role),
        disabled: payload.viewer.disabled,
      },
      policy: {
        remote_access_allowed: payload.viewer.policy.remoteAccessAllowed,
        playback_allowed: payload.viewer.policy.playbackAllowed,
        download_allowed: payload.viewer.policy.downloadAllowed,
        transcoding_allowed: payload.viewer.policy.transcodingAllowed,
        max_active_sessions: payload.viewer.policy.maxActiveSessions,
      },
    },
    access: {
      global: payload.access.global,
      libraries: payload.access.libraries.map((entry) => ({
        library_id: entry.libraryId,
        actions: entry.actions,
      })),
      devices: payload.access.devices.map((entry) => ({
        device_id: entry.deviceId,
        actions: entry.actions,
      })),
      sessions: payload.access.sessions.map((entry) => ({
        session_id: entry.sessionId,
        actions: entry.actions,
      })),
    },
    session: {
      id: payload.session.id,
      user_id: payload.session.userId,
      device_id: payload.session.deviceId,
      authentication_method: authenticationMethodFromGraphql(payload.session.authentication),
      last_seen_at: Number(payload.session.lastSeenAtMs),
      revoked: payload.session.revoked,
    },
    access_token: payload.accessToken,
    access_token_expires_at_ms: payload.accessTokenExpiresAtMs,
  });
}

function SessionProviderInner({ children }: { children: ReactNode }) {
  const endpoint = useMemo(() => resolveBrowserEndpoint(), []);
  const [ready, setReady] = useState(false);
  const [auth, setAuth] = useState<AuthSnapshot>(DEFAULT_AUTH);
  const [connection, setConnection] = useState<ConnectionSnapshot>(DEFAULT_CONNECTION);
  const initialRestore = useRef<Promise<void> | null>(null);
  const sessionRevision = useRef(0);
  const { recheck: recheckClientAuthorization } = useClientAuthorization();
  const client = useMemo(
    () => createVoltGraphqlClient(endpoint, auth.access_token),
    [endpoint, auth.access_token],
  );
  // Refresh authenticates with the HTTP-only cookie. Keep its client stable so
  // applying a new access token does not restart the restoration effect.
  const refreshClient = useMemo(() => createVoltGraphqlClient(endpoint, null), [endpoint]);

  const applyBrowserSession = useCallback((payload: BrowserSessionPayload) => {
    sessionRevision.current += 1;
    updateBrowserSessionHint(true);
    setAuth(toAuthSnapshot(payload));
    setConnection(
      normalizeConnectionSnapshot({
        state: "ready",
        last_error: null,
        invalidated_scopes: [],
      }),
    );
  }, []);

  const clearBrowserSession = useCallback(
    (state: ConnectionSnapshot["state"] = "signed_out", message: string | null = null) => {
      sessionRevision.current += 1;
      updateBrowserSessionHint(false);
      setAuth(DEFAULT_AUTH);
      setConnection(
        normalizeConnectionSnapshot({
          state,
          last_error: message,
          invalidated_scopes: [],
        }),
      );
    },
    [],
  );

  const consumeGraphqlError = useCallback(
    (error: CombinedError | Error | null | undefined) => {
      if (!error) {
        return;
      }
      const message = graphqlErrorMessage(error);
      if (isClientNotAuthorizedError(error)) {
        // This browser was revoked (or never approved): go back through the gate.
        recheckClientAuthorization();
        return;
      }
      if (isUnauthenticatedError(error) && auth.access_token) {
        clearBrowserSession("error", message);
        return;
      }
      setConnection((current) =>
        normalizeConnectionSnapshot({
          ...current,
          state: auth.access_token ? "error" : current.state,
          last_error: message,
          invalidated_scopes: [],
        } satisfies ConnectionSnapshot),
      );
    },
    [auth.access_token, clearBrowserSession, recheckClientAuthorization],
  );

  const refreshBrowserSession = useCallback(async () => {
    const revision = sessionRevision.current;
    setConnection(
      normalizeConnectionSnapshot({
        state: "restoring",
        last_error: null,
        invalidated_scopes: [],
      }),
    );
    try {
      const data = await expectGraphqlResult<{
        refreshBrowserSession: BrowserSessionPayload;
      }, object>(
        refreshClient
          .mutation(
            `
              mutation RefreshBrowserSession {
                refreshBrowserSession {
                  ${BROWSER_SESSION_FIELDS}
                }
              }
            `,
            {},
          )
          .toPromise(),
      );
      if (revision !== sessionRevision.current) {
        throw new Error("The browser session changed while it was being refreshed.");
      }
      applyBrowserSession(data.refreshBrowserSession);
      return toAuthSnapshot(data.refreshBrowserSession);
    } catch (error) {
      if (revision === sessionRevision.current) {
        clearBrowserSession("error", graphqlErrorMessage(error as Error));
      }
      throw error;
    }
  }, [applyBrowserSession, clearBrowserSession, refreshClient]);

  const signOutBrowser = useCallback(
    async (sessionId?: string | null) => {
      // Revoke on the server first; only then forget the session here. Showing
      // "signed out" while the refresh cookie still works would mislead the next
      // person at this browser.
      try {
        await expectGraphqlResult<
          { signOutBrowser: boolean },
          { sessionId: string | null }
        >(
          client
            .mutation(
              `
                mutation SignOutBrowser($sessionId: String) {
                  signOutBrowser(sessionId: $sessionId)
                }
              `,
              { sessionId: sessionId ?? null },
            )
            .toPromise(),
        );
        // The server answered, so this browser's session is over either way.
        clearBrowserSession("signed_out", null);
        return true;
      } catch (error) {
        console.error("Failed to revoke the browser session during sign-out", error);
        return false;
      }
    },
    [clearBrowserSession, client],
  );

  useEffect(() => {
    if (!shouldRestoreBrowserSession()) {
      setReady(true);
      return;
    }

    let active = true;
    initialRestore.current ??= refreshBrowserSession().then(
      () => {},
      (error) => {
        console.error("Failed to restore browser session", error);
      },
    );
    void initialRestore.current.then(() => {
      if (active) {
        setReady(true);
      }
    });

    return () => {
      active = false;
    };
  }, [refreshBrowserSession]);

  useEffect(() => {
    if (!auth.access_token || !auth.access_token_expires_at_ms) {
      return;
    }

    const refreshDelayMs = Math.max(auth.access_token_expires_at_ms - Date.now() - 30_000, 0);
    const timeoutId = window.setTimeout(() => {
      void refreshBrowserSession().catch((error) => {
        console.error("Failed to proactively refresh the browser session", error);
      });
    }, refreshDelayMs);

    return () => {
      window.clearTimeout(timeoutId);
    };
  }, [auth.access_token, auth.access_token_expires_at_ms, refreshBrowserSession]);

  const value = useMemo<SessionContextValue>(
    () => ({
      endpoint,
      ready,
      auth,
      connection,
      applyBrowserSession,
      clearBrowserSession,
      consumeGraphqlError,
      refreshBrowserSession,
      signOutBrowser,
    }),
    [
      endpoint,
      ready,
      auth,
      connection,
      applyBrowserSession,
      clearBrowserSession,
      consumeGraphqlError,
      refreshBrowserSession,
      signOutBrowser,
    ],
  );

  return (
    <SessionContext.Provider value={value}>
      <Provider value={client}>{children}</Provider>
    </SessionContext.Provider>
  );
}

export function SessionProvider({ children }: { children: ReactNode }) {
  return <SessionProviderInner>{children}</SessionProviderInner>;
}

export function useSession(): SessionContextValue {
  const value = useContext(SessionContext);
  if (!value) {
    throw new Error("useSession must be used within a SessionProvider");
  }
  return value;
}

export function useSessionClient() {
  return useClient();
}

export function useHandleGraphqlError(
  ...errors: Array<CombinedError | Error | null | undefined>
): void {
  const { consumeGraphqlError } = useSession();
  useEffect(() => {
    for (const error of errors) {
      if (error) {
        consumeGraphqlError(error);
      }
    }
  }, [consumeGraphqlError, ...errors]);
}

export async function signInBrowserWithClient(
  client: Client,
  input: {
    username: string;
    password: string;
    pin?: string;
    twoFactorCode?: string;
    device?: DeviceRegistration;
  },
): Promise<BrowserSessionPayload> {
  const data = await expectGraphqlResult<
    { signInBrowser: BrowserSessionPayload },
    {
      input: {
        username: string;
        password: string;
        pin?: string;
        twoFactorCode?: string;
        device: DeviceRegistration;
      };
    }
  >(
    client
      .mutation(
        `
          mutation SignInBrowser($input: SignInInput!) {
            signInBrowser(input: $input) {
              ${BROWSER_SESSION_FIELDS}
            }
          }
        `,
        {
          input: {
            username: input.username,
            password: input.password,
            ...(input.pin ? { pin: input.pin } : {}),
            ...(input.twoFactorCode ? {twoFactorCode:input.twoFactorCode} : {}),
            device: input.device ?? browserClientDevice(),
          },
        },
      )
      .toPromise(),
  );
  return data.signInBrowser;
}

export async function bootstrapOwnerBrowserWithClient(
  client: Client,
  input: {
    username: string;
    displayName: string;
    password: string;
    device?: DeviceRegistration;
  },
): Promise<BrowserSessionPayload> {
  const data = await expectGraphqlResult<
    { bootstrapOwnerBrowser: BrowserSessionPayload },
    {
      input: {
        username: string;
        displayName: string;
        password: string;
        device: DeviceRegistration;
      };
    }
  >(
    client
      .mutation(
        `
          mutation BootstrapOwnerBrowser($input: BootstrapOwnerInput!) {
            bootstrapOwnerBrowser(input: $input) {
              ${BROWSER_SESSION_FIELDS}
            }
          }
        `,
        {
          input: {
            username: input.username,
            displayName: input.displayName,
            password: input.password,
            device: input.device ?? browserClientDevice(),
          },
        },
      )
      .toPromise(),
  );
  return data.bootstrapOwnerBrowser;
}
