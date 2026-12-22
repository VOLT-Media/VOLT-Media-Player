import { useCallback, useRef, useState } from "react";
import type { AnyVariables } from "urql";
import type { DataDomain } from "@volt/web-foundation";

import { expectGraphqlResult, graphqlErrorMessage } from "./graphql";
import { useInvalidation } from "./invalidation";
import { useSessionClient } from "./session";

/**
 * Runs one change at a time for a form or page. `run` resolves to null when the
 * change failed (the reason is in `error`) or when another is still going.
 */
export function useAdminMutation() {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(async <TData, TVariables extends AnyVariables = AnyVariables>(
    query: string,
    variables: TVariables,
    domains: DataDomain[],
  ): Promise<TData | null> => {
    if (running.current) return null;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      const data = await expectGraphqlResult<TData, TVariables>(client.mutation(query, variables).toPromise());
      invalidate(domains);
      return data;
    } catch (reason) {
      setError(graphqlErrorMessage(reason as Error));
      return null;
    } finally {
      running.current = false;
      setBusy(false);
    }
  }, [client, invalidate]);

  return { run, busy, error, setError };
}
