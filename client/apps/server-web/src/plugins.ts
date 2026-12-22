import { useCallback, useEffect, useState } from "react";
import { loadPluginPages, useLanguage, type OpenablePluginPage, type PluginRequest } from "@volt/web-ui";

import { expectGraphqlResult, graphqlErrorMessage } from "./graphql";
import { useSessionClient } from "./session";

/** How the shared plugin pages talk to the server from here. */
export function usePluginRequest(): PluginRequest {
  const client = useSessionClient();
  return useCallback(async <T,>(query: string, variables: Record<string, unknown>) => {
    try {
      return await expectGraphqlResult<T, Record<string, unknown>>((query.startsWith("mutation")
        ? client.mutation(query, variables) : client.query(query, variables, { requestPolicy: "network-only" })).toPromise());
    } catch (reason) { throw new Error(graphqlErrorMessage(reason as Error)); }
  }, [client]);
}

/** Tells the menu that a plugin was installed, switched or removed. */
export const PLUGINS_CHANGED = "volt-plugins-changed";

/** Pages that plugins add to the menu. The server only names them to the owner. */
export function usePluginPages(allowed: boolean): OpenablePluginPage[] {
  const request = usePluginRequest();
  const language = useLanguage();
  const [pages, setPages] = useState<OpenablePluginPage[]>([]);
  useEffect(() => {
    if (!allowed) return;
    let turn = 0;
    const load = () => {
      const mine = ++turn;
      loadPluginPages(request, "admin").then(next => { if (mine === turn) setPages(next); }).catch(() => undefined);
    };
    load();
    window.addEventListener(PLUGINS_CHANGED, load);
    return () => { turn += 1; window.removeEventListener(PLUGINS_CHANGED, load); };
  }, [allowed, request, language]);
  return pages;
}
