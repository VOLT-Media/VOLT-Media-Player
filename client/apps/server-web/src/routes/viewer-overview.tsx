import { rich } from "@volt/web-ui";
import { currentLanguage, locale, t } from "@volt/web-foundation";
import { AdminSkeleton } from "../ui";
import { useEffect, useRef, useState } from "react";
import { useQuery } from "urql";
import { Panel, StatusChip, formatDurationMs } from "../ui";
import { useHandleGraphqlError } from "../session";
import type { ViewingSession } from "./streaming-analytics";

export type Viewer = { userId: string; username: string; displayName: string; lastSeenAtMs: number | null;
  playsLast30Days?: number; measuredWatchMs?: number | null; movies: number; tv: number; anime: number; plays: number; activeStreams: number };

/** Shared by every page that lists accounts or what they played. */
export const VIEWER_FIELDS = "{ userId username displayName lastSeenAtMs movies tv anime plays playsLast30Days measuredWatchMs activeStreams }";
export const SESSION_FIELDS = "{ id userId userName deviceName platform title mode state positionMs runtimeMs startedAtMs updatedAtMs active }";

function watchTime(value: number | null | undefined) {
  if (value == null) return t("Unavailable");
  return value === 0 ? "0m" : formatDurationMs(value);
}

const played = (session: ViewingSession) => session.positionMs === 0 ? "0m" : formatDurationMs(session.positionMs);

export function readableDate(value: number | string | null) {
  if (value == null) return t("Never");
  const date = new Date(Number(value));
  if (!Number.isFinite(date.getTime())) return t("Unavailable");
  if (currentLanguage() !== "en") return `${date.toLocaleDateString(locale(), { dateStyle: "medium" })} · ${date.toLocaleTimeString(locale(), { hour: "numeric", minute: "2-digit" })}`;
  const day = date.getDate();
  const suffix = day % 100 >= 11 && day % 100 <= 13 ? "th" : ({ 1: "st", 2: "nd", 3: "rd" }[day % 10] ?? "th");
  const weekday = date.toLocaleDateString("en-GB", { weekday: "short" });
  const month = date.toLocaleDateString("en-GB", { month: "short" }).slice(0, 3);
  const time = date.toLocaleTimeString("en-GB", { hour: "numeric", minute: "2-digit", hour12: true }).replace(/\s/g, "").toLowerCase();
  return `${weekday}, ${day}${suffix} ${month} ${date.getFullYear()} · ${time}`;
}

export function platformName(value: string) {
  return ({ web: t("Web browser"), flutter_android: "Android", flutter_ios: "iPhone / iPad", flutter_macos: "Mac",
    flutter_windows: "Windows", flutter_linux: "Linux", android_tv: "Android TV" }[value] ?? value.replaceAll("_", " "));
}
export function playbackName(value: string) {
  return ({ direct_file: t("Direct play"), hls_remux: t("Direct stream"), hls_transcode: t("Transcode") }[value] ?? value.replaceAll("_", " "));
}
export function stateName(session: ViewingSession) {
  if (session.state === "failed") return t("Playback failed");
  if (session.active) return session.state === "paused" ? t("Paused") : t("Watching");
  if (session.runtimeMs && session.positionMs >= session.runtimeMs * .9) return t("Finished");
  return session.positionMs > 0 ? t("Part watched") : t("Not started");
}

const HISTORY_QUERY = `query ViewerHistory($userId: String!, $cursor: String) { viewerHistory: viewerSessions(userId: $userId, cursor: $cursor, limit: 40) { sessions ${SESSION_FIELDS} nextCursor } }`;
type HistoryPage = { sessions: ViewingSession[]; nextCursor: string | null };

function HistoryBatch({ userId, cursor, last, onMore }: { userId: string; cursor: string | null; last: boolean; onMore: (cursor: string) => void }) {
  const [result, retry] = useQuery<{ viewerHistory: HistoryPage }>({ query: HISTORY_QUERY, variables: { userId, cursor }, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  if (result.error) return <div className="error-card" role="alert">{t("Could not load this history.")} <button className="secondary-button" onClick={() => retry({ requestPolicy: "network-only" })}>{t("Try again")}</button></div>;
  if (!result.data) return <AdminSkeleton label={t("Loading watch history…")} />;
  const page = result.data.viewerHistory;
  return <>
    {page.sessions.length === 0 && cursor === null && <p className="chart-empty">{t("This user hasn’t played anything yet.")}</p>}
    <ol className="viewer-history-list">
      {page.sessions.map(session => <li key={session.id}>
        <div className="history-item-heading"><strong>{session.title}</strong><StatusChip tone={session.active ? "good" : session.state === "failed" ? "bad" : "neutral"}>{stateName(session)}</StatusChip></div>
        <p><time dateTime={new Date(session.startedAtMs).toISOString()}>{readableDate(session.startedAtMs)}</time></p>
        <div className="history-item-meta"><span>{platformName(session.platform)} · {session.deviceName}</span><span>{playbackName(session.mode)}</span></div>
        <div className="stream-progress"><span style={{ width: `${session.runtimeMs ? Math.min(100, Math.max(0, session.positionMs / session.runtimeMs * 100)) : 0}%` }} /></div>
        <p className="history-item-progress">{session.runtimeMs ? t("{position} of {duration}", { position: played(session), duration: formatDurationMs(session.runtimeMs) }) : `${played(session)} · ${t("duration unavailable")}`}</p>
      </li>)}
    </ol>
    {last && (page.nextCursor ? <button className="secondary-button history-more" onClick={() => onMore(page.nextCursor!)}>{t("Load older activity")}</button>
      : page.sessions.length > 0 && <p className="field-help history-end">{t("You’re up to date — this is all retained watch history.")}</p>)}
  </>;
}

type ExportHistory = (viewer: Viewer) => Promise<void>;

function ViewerHistory({ viewer, onClose, exportHistory, inline = false }: { viewer: Viewer; onClose: () => void; exportHistory?: ExportHistory; inline?: boolean }) {
  const [exportBusy, setExportBusy] = useState(false);
  const [exportError, setExportError] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const [cursors, setCursors] = useState<Array<string | null>>([null]);
  useEffect(() => {
    if (inline) return;
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    closeButton.current?.focus();
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => { document.body.style.overflow = previousOverflow; previous?.focus(); };
  }, [inline]);
  const content = <>
    <header className="viewer-dialog-heading"><div><span className="eyebrow">{t("Watch history")}</span><h2 id="viewer-history-title">{viewer.displayName}</h2><p>{t("@{username} · Last seen {readableDate}", { username: viewer.username, readableDate: readableDate(viewer.lastSeenAtMs) })}</p></div>
      {!inline && <button ref={closeButton} className="icon-button" aria-label={t("Close user history")} onClick={onClose}>×</button>}</header>
    <div className="viewer-dialog-body"><div className="viewer-history-counts"><span>{rich("Plays in 30 days {count}", { count: <strong>{viewer.playsLast30Days ?? t("Unavailable")}</strong> })}</span><span>{rich("Watch time {time}", { time: <strong>{watchTime(viewer.measuredWatchMs)}</strong> })}</span><span>{rich("Titles played {count}", { count: <strong>{viewer.movies + viewer.tv + viewer.anime}</strong> })}</span></div>
      <p className="field-help">{t("Distinct movies and episodes played. Replays count once. Sessions below run from newest to oldest.")}</p>
      {exportHistory && <button type="button" className="secondary-button" disabled={exportBusy} onClick={async () => {
        setExportBusy(true); setExportError("");
        try { await exportHistory(viewer); }
        catch (error) { setExportError(error instanceof Error ? error.message : t("Export failed.")); }
        finally { setExportBusy(false); }
      }}>{exportBusy ? t("Exporting…") : t("Export CSV")}</button>}
      {exportError && <p role="alert" className="error-card">{exportError}</p>}
      {cursors.map((cursor, index) => <HistoryBatch key={cursor ?? "first"} userId={viewer.userId} cursor={cursor} last={index === cursors.length - 1}
        onMore={next => setCursors(previous => previous.includes(next) ? previous : [...previous, next])} />)}
    </div>
  </>;
  return inline ? <section className="panel user-history-detail" aria-labelledby="viewer-history-title">{content}</section> :
    <dialog ref={dialog} className="viewer-dialog" aria-labelledby="viewer-history-title" onCancel={event => { event.preventDefault(); onClose(); }}>{content}</dialog>;
}

export function ViewerOverview({ viewers, exportHistory }: { viewers: Viewer[]; exportHistory?: ExportHistory }) {
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Viewer | null>(null);
  const visible = viewers.filter(viewer => `${viewer.displayName} ${viewer.username}`.toLowerCase().includes(filter.trim().toLowerCase()));
  const detail = viewers.find(viewer => viewer.userId === selected?.userId) ?? (exportHistory ? visible[0] : null);
  const list = <Panel title={t("Users overview")}>
    <div className="history-toolbar"><p className="muted-copy">{t("Select a user to see their watch history.")}</p><input type="search" aria-label={t("Find a user")} placeholder={t("Find a user…")} value={filter} onChange={event => setFilter(event.target.value)} /></div>
    <div className="viewer-list">{visible.map(viewer => <button className="viewer-row" key={viewer.userId} onClick={() => setSelected(viewer)} aria-pressed={exportHistory ? detail?.userId === viewer.userId : undefined} aria-label={t("View {displayName} watch history", { displayName: viewer.displayName })}>
      <span className="viewer-avatar">{viewer.displayName.slice(0, 1).toUpperCase()}</span>
      <span className="viewer-identity"><strong>{viewer.displayName}</strong><span>@{viewer.username}</span><span>{t("Last seen {readableDate}", { readableDate: readableDate(viewer.lastSeenAtMs) })}</span></span>
      {viewer.activeStreams > 0 && <StatusChip tone="good">{t("Watching now")}</StatusChip>}
      <span className="viewer-counts"><span>{rich("Plays in 30 days {count}", { count: <strong>{viewer.playsLast30Days ?? t("Unavailable")}</strong> })}</span><span>{rich("Watch time {time}", { time: <strong>{watchTime(viewer.measuredWatchMs)}</strong> })}</span></span><span className="viewer-chevron" aria-hidden="true">›</span>
    </button>)}</div>
    {visible.length === 0 && <p className="history-empty muted-copy">{viewers.length ? t("No users match your search.") : t("Your users will appear here once an account is created.")}</p>}
    <p className="field-help">{t("Watch time uses recorded playback intervals. Plays count sessions started in the past 30 days with playback progress.")}</p>
    {!exportHistory && selected && <ViewerHistory key={selected.userId} viewer={viewers.find(viewer => viewer.userId === selected.userId) ?? selected} exportHistory={exportHistory} onClose={() => setSelected(null)} />}
  </Panel>;
  return exportHistory ? <div className="users-history-split">{list}{detail && <ViewerHistory inline key={detail.userId} viewer={detail} onClose={() => setSelected(null)} exportHistory={exportHistory} />}</div> : list;
}
