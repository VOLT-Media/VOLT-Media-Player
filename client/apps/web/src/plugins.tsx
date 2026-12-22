import { useCallback, useEffect, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { loadPluginPages, PluginPage, pluginPageRoute, useLanguage, type OpenablePluginPage, type PluginRequest } from "@volt/web-ui";
import { accountRequest } from "./auth/account-request";
import { BrowseArtwork } from "./browse";
import { isTelevision } from "./device";
import { useInbox } from "./notifications/inbox";
import type { VoltRuntimeLike } from "./runtime/module";
import { SavedDialog } from "./saved-lists";
import "./plugins.css";

export const PLUGIN_PAGE_ROUTE = "/player/plugins/:plugin/:page";

function usePluginRequest(runtime: VoltRuntimeLike): PluginRequest {
  return useCallback((query, variables) => accountRequest(query, variables, runtime.authSnapshot?.()?.access_token), [runtime]);
}

/** Pages that plugins add to the player. None when no plugin is installed. */
export function usePlayerPluginPages(runtime: VoltRuntimeLike): OpenablePluginPage[] {
  const request = usePluginRequest(runtime);
  const language = useLanguage();
  const [pages, setPages] = useState<OpenablePluginPage[]>([]);
  useEffect(() => {
    let active = true;
    loadPluginPages(request, "player").then(next => { if (active) setPages(next); }).catch(() => undefined);
    return () => { active = false; };
  }, [request, language]);
  return pages;
}

export function PlayerPluginPage({ runtime }: { runtime: VoltRuntimeLike }) {
  const { plugin = "", page = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const request = usePluginRequest(runtime);
  // What a plugin tells somebody often changes its page too. The inbox is checked every minute.
  const news = useInbox()?.inbox?.notifications.find(item => item.kind === "plugin")?.updatedAtMs;
  return <PluginPage key={`${plugin}/${page}`} plugin={plugin} page={page} request={request} news={news}
    search={params.get("q") ?? ""} onSearch={text => setParams(text ? { q: text } : {}, { replace: true })}
    // The Search page has the on-screen keyboard.
    searchElsewhere={isTelevision(navigator.userAgent) ? "/player/discover" : undefined}
    poster={(url, title) => <BrowseArtwork url={url} title={title} />}
    dialog={({ title, onClose, children }) => <SavedDialog label={title} onClose={onClose}><h2>{title}</h2>{children}</SavedDialog>}
    link={({ to, ...rest }) => <Link to={to} {...rest} />} />;
}

/** Under the results of a search in the library: what plugins can do with the same words. */
export function PluginSearchOffers({ runtime, query }: { runtime: VoltRuntimeLike; query: string }) {
  const pages = usePlayerPluginPages(runtime);
  if (query.length < 2) return null;
  return <>{pages.filter(page => page.searchText && page.searchButton).map(page => <p key={`${page.plugin}/${page.page}`} className="plugin-search-offer">
    {page.searchText} <Link className="secondary-button" to={`${pluginPageRoute("player", page.plugin, page.page)}?q=${encodeURIComponent(query)}`}>{page.searchButton}</Link></p>)}</>;
}
