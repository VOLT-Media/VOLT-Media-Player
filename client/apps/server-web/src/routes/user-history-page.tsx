import { t } from "@volt/web-foundation";
import "./account-pages.css";
import { useQuery } from "urql";
import { expectGraphqlResult } from "../graphql";
import { useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError, useSessionClient } from "../session";
import { AdminSkeleton, PageSection } from "../ui";
import { SESSION_FIELDS, VIEWER_FIELDS, ViewerOverview, type Viewer } from "./viewer-overview";
import type { ViewingSession } from "./streaming-analytics";

type History = { viewerHistory: { sessions: ViewingSession[]; nextCursor: string | null } };

function csvField(value: string | number | null) {
  const text = String(value ?? "");
  const safe = /^\s*[=+@-]|^[\t\r\n]/.test(text) ? "'" + text : text;
  return '"' + safe.replaceAll('"', '""') + '"';
}

export function historyCsv(sessions: ViewingSession[]) {
  const columns = ["Title","Started (UTC)","Device","Platform","Stream type","Playback position (ms)","Runtime (ms)"];
  const rows = sessions.map(s => [s.title,new Date(s.startedAtMs).toISOString(),s.deviceName,s.platform,s.mode,s.positionMs,s.runtimeMs]);
  return [columns,...rows].map(row => row.map(csvField).join(",")).join("\r\n");
}

export function UserHistoryPage() {
  const client = useSessionClient();
  const [result, retry] = useQuery<{viewerOverview: Viewer[]}>({query:`query UsersAndHistory { viewerOverview: viewerSummaries ${VIEWER_FIELDS} }`,requestPolicy:"network-only"});
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["identity","sessions"], retry);
  async function exportHistory(viewer: Viewer) {
    const sessions: ViewingSession[] = [];
    const seen = new Set<string>();
    let cursor: string | null = null;
    do {
      const data: History = await expectGraphqlResult<History, { userId: string; cursor: string | null }>(
        client.query(`query ExportViewerHistory($userId: String!, $cursor: String) {
          viewerHistory: viewerSessions(userId: $userId, cursor: $cursor, limit: 100) { sessions ${SESSION_FIELDS} nextCursor }
        }`, {userId:viewer.userId,cursor}, {requestPolicy:"network-only"}).toPromise());
      sessions.push(...data.viewerHistory.sessions);
      cursor = data.viewerHistory.nextCursor;
      if (cursor && seen.has(cursor)) throw new Error(t("The server repeated a history page. Try exporting again."));
      if (cursor) seen.add(cursor);
    } while (cursor);
    const url = URL.createObjectURL(new Blob(["\uFEFF",historyCsv(sessions)], {type:"text/csv;charset=utf-8"}));
    try {
      const link = document.createElement("a");
      link.href=url; link.download=`volt-history-${viewer.username.replace(/[^\w.-]/g,"_")}.csv`;
      document.body.append(link);link.click();link.remove();
    } finally { window.setTimeout(() => URL.revokeObjectURL(url), 1000); }
  }
  return <PageSection title={t("Users & history")} description={t("Viewing activity and retained playback history by account.")}>
    {result.error && <div role="alert" className="error-card">{t("Could not load users.")} <button className="secondary-button" onClick={() => retry({requestPolicy:"network-only"})}>{t("Try again")}</button></div>}
    {!result.data && !result.error && <AdminSkeleton label={t("Loading viewers…")} />}
    {result.data && <ViewerOverview viewers={result.data.viewerOverview} exportHistory={exportHistory} />}
  </PageSection>;
}
