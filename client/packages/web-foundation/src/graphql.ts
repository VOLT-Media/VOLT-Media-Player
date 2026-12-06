import { createClient } from "graphql-ws";

export type GraphqlRequest = {
  query: string;
  variables?: unknown;
  accessToken?: string | null;
};

export type GraphqlEnvelope<T> = {
  data?: T;
  errors?: Array<{ message?: string; extensions?: { code?: string } }>;
};

export async function executeGraphqlEnvelope<T>(
  endpoint: string,
  request: GraphqlRequest,
): Promise<GraphqlEnvelope<T>> {
  const response = await fetch(`${endpoint}/graphql`, {
    method: "POST",
    credentials: "include",
    headers: {
      "content-type": "application/json",
      ...(request.accessToken ? { authorization: `Bearer ${request.accessToken}` } : {}),
    },
    body: JSON.stringify({
      query: request.query,
      variables: request.variables ?? {},
    }),
  });

  return (await response.json()) as GraphqlEnvelope<T>;
}

export async function executeGraphqlRequest<T>(
  endpoint: string,
  request: GraphqlRequest,
): Promise<T> {
  const payload = await executeGraphqlEnvelope<T>(endpoint, request);
  if (payload.errors?.length) {
    throw new Error(payload.errors.map((error) => error.message ?? "GraphQL error").join("\n"));
  }
  if (!payload.data) {
    throw new Error("GraphQL request completed without a data payload");
  }
  return payload.data;
}

export function subscribeToEventTopics(
  endpoint: string,
  accessToken: string,
  callback: (event: { topic: string }) => void,
): () => void {
  const client = createClient({
    url: `${endpoint.replace(/^http/, "ws")}/graphql`,
    connectionParams: {
      accessToken,
    },
  });

  return client.subscribe(
    {
      query: `
        subscription BrowserAdminEvents {
          events {
            topic
          }
        }
      `,
    },
    {
      next: (payload) => {
        const event = (payload.data as { events?: { topic: string } } | undefined)?.events;
        if (event) {
          callback(event);
        }
      },
      error: (error) => {
        console.error("Volt event subscription failed", error);
      },
      complete: () => {},
    },
  );
}
