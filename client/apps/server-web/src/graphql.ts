import { accountErrorMessage, msg, t } from "@volt/web-foundation";
import { createClient as createWsClient } from "graphql-ws";
import {
  CombinedError,
  createClient,
  fetchExchange,
  mapExchange,
  type AnyVariables,
  type Client,
  type OperationResult,
} from "urql";

export type GraphqlErrorShape = {
  message?: string;
  extensions?: {
    code?: string;
  };
};

type WsClientEntry = {
  client: ReturnType<typeof createWsClient>;
  refCount: number;
};

const wsClients = new Map<string, WsClientEntry>();

export type BrowserSessionPayload = {
  viewer: {
    id: string;
    username: string;
    displayName: string;
    disabled: boolean;
    role: string;
    policy: {
      remoteAccessAllowed: boolean;
      playbackAllowed: boolean;
      downloadAllowed: boolean;
      transcodingAllowed: boolean;
      maxActiveSessions: number | null;
    };
  };
  access: {
    global: string[];
    libraries: Array<{ libraryId: string; actions: string[] }>;
    devices: Array<{ deviceId: string; actions: string[] }>;
    sessions: Array<{ sessionId: string; actions: string[] }>;
  };
  session: {
    id: string;
    userId: string;
    deviceId: string;
    authentication: string;
    lastSeenAtMs: number;
    revoked: boolean;
  };
  accessToken: string;
  accessTokenExpiresAtMs: number;
};

export const USER_POLICY_FIELDS = `
  remoteAccessAllowed
  playbackAllowed
  downloadAllowed
  transcodingAllowed
  maxActiveSessions
`;

export const VIEWER_FIELDS = `
  id
  username
  displayName
  disabled
  role
  policy {
    ${USER_POLICY_FIELDS}
  }
`;

export const ACCESS_FIELDS = `
  global
  libraries {
    libraryId
    actions
  }
  devices {
    deviceId
    actions
  }
  sessions {
    sessionId
    actions
  }
`;

export const SESSION_FIELDS = `
  id
  userId
  deviceId
  authentication
  lastSeenAtMs
  revoked
`;

export const BROWSER_SESSION_FIELDS = `
  viewer {
    ${VIEWER_FIELDS}
  }
  access {
    ${ACCESS_FIELDS}
  }
  session {
    ${SESSION_FIELDS}
  }
  accessToken
  accessTokenExpiresAtMs
`;

function graphqlUrl(endpoint: string): string {
  return `${endpoint}/graphql`;
}

function graphqlWsUrl(endpoint: string): string {
  return `${endpoint.replace(/^http/, "ws")}/graphql`;
}

export function createVoltGraphqlClient(
  endpoint: string,
  accessToken: string | null,
): Client {
  return createClient({
    url: graphqlUrl(endpoint),
    exchanges: [
      // Pages show error.message as it is, and urql starts it with "[GraphQL]".
      mapExchange({ onError(error) { error.message = graphqlErrorMessage(error); } }),
      fetchExchange,
    ],
    preferGetMethod: false,
    fetchOptions: () => ({
      method: "POST",
      credentials: "include",
      headers: {
        ...(accessToken ? { authorization: `Bearer ${accessToken}` } : {}),
      },
    }),
  });
}

export async function expectGraphqlResult<TData, TVariables extends AnyVariables>(
  operation: PromiseLike<OperationResult<TData, TVariables>>,
): Promise<TData> {
  const result = await operation;
  if (result.error) {
    throw result.error;
  }
  if (!result.data) {
    throw new Error("GraphQL request completed without a data payload");
  }
  return result.data;
}

/** Plain-language copy for server error codes an admin can act on. */
export const FRIENDLY_ERROR_MESSAGES: Readonly<Record<string, string>> = {
  OWNER_PROTECTED:
    msg("The server owner is always an admin. Their role can’t be changed, and the account can’t be disabled or deleted."),
  LAST_ADMIN:
    msg("This is the last active admin. Make another account an admin before changing this one."),
};

export function graphqlErrorMessage(error: CombinedError | Error | null | undefined): string {
  if (!error) {
    return t("GraphQL request failed");
  }
  if (error instanceof CombinedError) {
    const code = (error.graphQLErrors[0]?.extensions?.code as string | undefined)?.toUpperCase();
    const friendly = code ? FRIENDLY_ERROR_MESSAGES[code] : undefined;
    if (friendly) {
      return t(friendly);
    }
    const graphqlMessage = error.graphQLErrors[0]?.message?.trim();
    if (graphqlMessage) {
      return accountErrorMessage(code, graphqlMessage) ?? graphqlMessage;
    }
    if (error.networkError instanceof Error && error.networkError.message.trim()) {
      return error.networkError.message;
    }
  }
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }
  return t("GraphQL request failed");
}

export function isUnauthenticatedError(
  error: CombinedError | Error | null | undefined,
): boolean {
  return (
    error instanceof CombinedError &&
    error.graphQLErrors.some(
      (graphqlError) =>
        (graphqlError.extensions?.code as string | undefined)?.toUpperCase() ===
        "UNAUTHENTICATED",
    )
  );
}

export function isClientNotAuthorizedError(
  error: CombinedError | Error | null | undefined,
): boolean {
  return (
    error instanceof CombinedError &&
    error.graphQLErrors.some(
      (graphqlError) =>
        (graphqlError.extensions?.code as string | undefined)?.toUpperCase() ===
        "CLIENT_NOT_AUTHORIZED",
    )
  );
}

export function subscribeToGraphql<TData>(
  endpoint: string,
  accessToken: string,
  request: {
    query: string;
    variables?: Record<string, unknown>;
  },
  handlers: {
    next: (payload: TData) => void;
    error?: (error: unknown) => void;
  },
): () => void {
  const clientKey = `${graphqlWsUrl(endpoint)}::${accessToken}`;
  let entry = wsClients.get(clientKey);
  if (!entry) {
    entry = {
      client: createWsClient({
        url: graphqlWsUrl(endpoint),
        connectionParams: {
          accessToken,
        },
      }),
      refCount: 0,
    };
    wsClients.set(clientKey, entry);
  }
  entry.refCount += 1;

  const unsubscribe = entry.client.subscribe(
    {
      query: request.query,
      variables: request.variables,
    },
    {
      next: (payload) => {
        if (payload.data) {
          handlers.next(payload.data as TData);
        }
      },
      error: (error) => {
        handlers.error?.(error);
      },
      complete: () => {},
    },
  );

  return () => {
    unsubscribe();
    const current = wsClients.get(clientKey);
    if (!current) {
      return;
    }
    current.refCount -= 1;
    if (current.refCount <= 0) {
      current.client.dispose();
      wsClients.delete(clientKey);
    }
  };
}
