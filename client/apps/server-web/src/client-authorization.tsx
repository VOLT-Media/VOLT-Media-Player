import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { browserDeviceId, resolveBrowserEndpoint, type DeviceRegistration, t } from "@volt/web-foundation";

import { OwnerSetupElsewhere, rich } from "@volt/web-ui";

import { FullPageMessage } from "./ui";

/** Shared with the browser player: one browser is one authorised client. */
export const BROWSER_CLIENT_DEVICE_ID_KEY = "volt.browser.client_device_id";

const MIN_POLL_SECONDS = 3;
const MAX_POLL_SECONDS = 15;

export type ClientAuthorizationStateName = "PENDING" | "APPROVED" | "DENIED" | "REVOKED";

type ClientAuthorizationRequest = {
  state: ClientAuthorizationStateName;
  pairingCode: string | null;
  clientToken: string | null;
  pollAfterSeconds: number;
};

export type ClientGateState =
  | { kind: "checking" }
  | { kind: "approved" }
  | { kind: "pending"; pairingCode: string | null }
  | { kind: "rejected"; state: "DENIED" | "REVOKED" }
  /** No owner yet, and only the server computer may create one. */
  | { kind: "owner-setup-elsewhere" }
  | { kind: "error"; message: string };

type ClientAuthorizationContextValue = {
  state: ClientGateState;
  /** Re-checks authorisation, e.g. after a request failed with CLIENT_NOT_AUTHORIZED. */
  recheck: () => void;
};

const ClientAuthorizationContext = createContext<ClientAuthorizationContextValue | null>(null);

class GraphqlRequestError extends Error {
  constructor(
    message: string,
    readonly code: string | null,
  ) {
    super(message);
  }
}

/** Stable per-browser identity, shared with the browser player. */
export function browserClientDevice(): DeviceRegistration {
  const clientDeviceId = browserDeviceId();
  return { clientDeviceId, name: "VOLT Admin (browser)", platform: "web" };
}

async function postGraphql<TData>(
  endpoint: string,
  query: string,
  variables: Record<string, unknown>,
): Promise<TData> {
  const response = await fetch(`${endpoint}/graphql`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ query, variables }),
  });
  const payload = (await response.json()) as {
    data?: TData;
    errors?: Array<{ message?: string; extensions?: { code?: string } }>;
  };
  const firstError = payload.errors?.[0];
  if (firstError || !payload.data) {
    throw new GraphqlRequestError(
      firstError?.message ?? t("Request failed ({status})", { status: response.status }),
      firstError?.extensions?.code ?? null,
    );
  }
  return payload.data;
}

async function readHandshake(endpoint: string, clientDeviceId: string): Promise<{ approved: boolean; ownerSetupRequired: boolean }> {
  const response = await fetch(
    `${endpoint}/api/volt/handshake?clientDeviceId=${encodeURIComponent(clientDeviceId)}`,
    { credentials: "include", cache: "no-store" },
  );
  if (response.status === 404) {
    // Servers without client authorization have nothing to approve.
    return { approved: true, ownerSetupRequired: false };
  }
  if (!response.ok) {
    throw new Error(t("Couldn't reach the server ({status}).", { status: response.status }));
  }
  const body = (await response.json()) as { product?: string; clientAuthorization?: string; ownerSetupRequired?: boolean | null };
  if (body.product !== "volt") {
    throw new Error(t("This address is not a VOLT server."));
  }
  return { approved: body.clientAuthorization === "approved", ownerSetupRequired: body.ownerSetupRequired === true };
}

const REQUEST_FIELDS = `
  state
  pairingCode
  clientToken
  pollAfterSeconds
`;

async function requestAuthorization(
  endpoint: string,
  device: DeviceRegistration,
): Promise<ClientAuthorizationRequest> {
  const request = () => postGraphql<{ requestClientAuthorization: ClientAuthorizationRequest }>(
    endpoint,
    `
      mutation RequestClientAuthorization($input: ClientAuthorizationInput!) {
        requestClientAuthorization(input: $input) {
          ${REQUEST_FIELDS}
        }
      }
    `,
    { input: device },
  ).then((data) => data.requestClientAuthorization);
  try { return await request(); }
  catch (error) {
    if (!(error instanceof GraphqlRequestError) || error.code !== "CLIENT_NOT_AUTHORIZED") throw error;
    device.clientDeviceId = browserDeviceId(true);
    return request();
  }
}

function authorizationStatus(
  endpoint: string,
  clientDeviceId: string,
): Promise<ClientAuthorizationRequest> {
  return postGraphql<{ clientAuthorizationStatus: ClientAuthorizationRequest }>(
    endpoint,
    `
      query ClientAuthorizationStatus($clientDeviceId: String!) {
        clientAuthorizationStatus(clientDeviceId: $clientDeviceId) {
          ${REQUEST_FIELDS}
        }
      }
    `,
    { clientDeviceId },
  ).then((data) => data.clientAuthorizationStatus);
}

function stateFromRequest(request: ClientAuthorizationRequest): ClientGateState {
  switch (request.state) {
    case "APPROVED":
      return { kind: "approved" };
    case "PENDING":
      return { kind: "pending", pairingCode: request.pairingCode };
    default:
      return { kind: "rejected", state: request.state };
  }
}

/**
 * Makes sure this browser is an authorised Volt client before anything else talks
 * to the server. The server sets the `volt_client` cookie when it approves us.
 */
export function ClientAuthorizationProvider({
  children,
  endpoint: endpointOverride,
}: {
  children: ReactNode;
  endpoint?: string;
}) {
  const endpoint = useMemo(() => endpointOverride ?? resolveBrowserEndpoint(), [endpointOverride]);
  const device = useMemo(() => browserClientDevice(), []);
  const [state, setState] = useState<ClientGateState>({ kind: "checking" });
  const [attempt, setAttempt] = useState(0);
  const pollDelayRef = useRef(MIN_POLL_SECONDS);

  const recheck = useCallback(() => {
    setState({ kind: "checking" });
    setAttempt((current) => current + 1);
  }, []);

  useEffect(() => {
    let active = true;
    let timer: number | undefined;

    const schedulePoll = (afterSeconds: number) => {
      const delay = Math.min(Math.max(afterSeconds, pollDelayRef.current), MAX_POLL_SECONDS);
      pollDelayRef.current = Math.min(Math.ceil(delay * 1.5), MAX_POLL_SECONDS);
      timer = window.setTimeout(() => void poll(), delay * 1000);
    };

    const apply = (request: ClientAuthorizationRequest) => {
      if (!active) return;
      setState(stateFromRequest(request));
      if (request.state === "PENDING") {
        schedulePoll(request.pollAfterSeconds);
      }
    };

    const poll = async () => {
      try {
        apply(await authorizationStatus(endpoint, device.clientDeviceId));
      } catch (error) {
        if (!active) return;
        if (error instanceof GraphqlRequestError && error.code === "NOT_FOUND") {
          // The request was forgotten server-side; ask again.
          try {
            apply(await requestAuthorization(endpoint, device));
            return;
          } catch {
            // Fall through to a slower retry.
          }
        }
        schedulePoll(MAX_POLL_SECONDS);
      }
    };

    void (async () => {
      pollDelayRef.current = MIN_POLL_SECONDS;
      try {
        const handshake = await readHandshake(endpoint, device.clientDeviceId);
        if (handshake.approved) {
          if (active) setState({ kind: "approved" });
          return;
        }
        const request = await requestAuthorization(endpoint, device);
        if (handshake.ownerSetupRequired && request.state !== "APPROVED") {
          if (active) setState({ kind: "owner-setup-elsewhere" });
          return;
        }
        apply(request);
      } catch (error) {
        if (active) {
          setState({
            kind: "error",
            message: error instanceof Error ? error.message : t("Couldn't reach the server."),
          });
        }
      }
    })();

    return () => {
      active = false;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [attempt, device, endpoint]);

  const value = useMemo(() => ({ state, recheck }), [state, recheck]);

  return (
    <ClientAuthorizationContext.Provider value={value}>
      {state.kind === "approved" ? (
        children
      ) : (
        <ClientAuthorizationScreen state={state} onRetry={recheck} />
      )}
    </ClientAuthorizationContext.Provider>
  );
}

export function useClientAuthorization(): ClientAuthorizationContextValue {
  const value = useContext(ClientAuthorizationContext);
  return value ?? { state: { kind: "approved" }, recheck: () => {} };
}

function ClientAuthorizationScreen({
  state,
  onRetry,
}: {
  state: Exclude<ClientGateState, { kind: "approved" }>;
  onRetry: () => void;
}) {
  if (state.kind === "checking") {
    return <FullPageMessage title={t("Connecting to VOLT")} body={t("Checking this browser with your server…")} />;
  }

  if (state.kind === "owner-setup-elsewhere") {
    return <div className="sign-in-page"><OwnerSetupElsewhere path="/admin/" onRetry={onRetry} /></div>;
  }

  const address = typeof window === "undefined" ? "" : window.location.host;

  return (
    <div className="sign-in-page">
      <section className="auth-card auth-card--server client-gate" aria-live="polite">
        <span className="eyebrow">{t("VOLT Admin")}</span>
        {state.kind === "pending" ? (
          <>
            <h1>{t("Waiting for approval")}</h1>
            <p>
              {t("This browser needs to be approved before it can manage {address}.", { address: address || t("this server") })}
            </p>
            {state.pairingCode ? (
              <div className="pairing-code" aria-label={t("Pairing code")}>
                {state.pairingCode}
              </div>
            ) : null}
            <p>{rich("Approve it from a signed-in admin under <b>Devices</b>, or on the server run {command}. This page continues on its own once approved.", { b: text => <strong>{text}</strong>, command: <code>volt clients approve {state.pairingCode ?? "<code>"}</code> })}</p>
          </>
        ) : state.kind === "rejected" ? (
          <>
            <h1>{state.state === "REVOKED" ? t("Access revoked") : t("Request denied")}</h1>
            <p>
              {state.state === "REVOKED"
                ? t("An admin revoked this browser's access to the server.")
                : t("An admin denied this browser's request to use the server.")}
            </p>
            <button className="primary-button" onClick={onRetry} type="button">
              {t("Request access again")}
            </button>
          </>
        ) : (
          <>
            <h1>{t("Couldn't reach the server")}</h1>
            <div className="error-card" role="alert">
              {state.message}
            </div>
            <button className="primary-button" onClick={onRetry} type="button">
              {t("Try again")}
            </button>
          </>
        )}
      </section>
    </div>
  );
}
