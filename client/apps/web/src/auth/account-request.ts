import { t } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "../runtime/adapters";

type GraphqlResult<T> = { data?: T | null; errors?: Array<{ message?: string; extensions?: { code?: string } }> };

/** A GraphQL call outside the player runtime, which has no account management.
 * Failures carry the server's error code, so `errorMessage` can word them. */
export async function accountRequest<T>(query: string, variables: Record<string, unknown> = {}, accessToken?: string | null): Promise<T> {
  let result: GraphqlResult<T>;
  try {
    result = (await new BrowserTransportAdapter(window.location.origin).execute({
      query, variables, ...(accessToken ? { access_token: accessToken } : {}),
    })) as GraphqlResult<T>;
  } catch {
    throw new Error(t("The server can't be reached. Check the connection and try again."));
  }
  const failure = result.errors?.[0];
  if (failure || !result.data) {
    throw Object.assign(new Error(failure?.message || t("The server did not answer. Try again.")), { code: failure?.extensions?.code });
  }
  return result.data;
}
