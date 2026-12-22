import { rich } from "@volt/web-ui";
import { locale, t } from "@volt/web-foundation";
import { AdminSkeleton } from "../ui";
import { chartSegments } from "./chart-series";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery } from "urql";
import { Panel, StatTile, StatusChip, formatDurationMs } from "../ui";
import { useHandleGraphqlError } from "../session";
import { StopStreamDialog } from "./stop-stream-dialog";
import { SESSION_FIELDS, VIEWER_FIELDS, platformName, playbackName, stateName, type Viewer } from "./viewer-overview";

export type UploadPoint = { occurredAtMs: number; localBytesPerSec: number; remoteBytesPerSec: number };
export type ViewingSession = { id: string; userId: string; userName: string; deviceName: string; platform: string; title: string;
  mode: string; state: string; positionMs: number; runtimeMs: number | null; startedAtMs: number; updatedAtMs: number; active: boolean };
const QUERY = `query StreamingAnalytics($input: OperationsHistoryInputType!) {
  uploadHistory: uploadSamples(input: $input) { occurredAtMs localBytesPerSec remoteBytesPerSec }
  viewingHistory: viewingSessions ${SESSION_FIELDS} viewerOverview: viewerSummaries ${VIEWER_FIELDS} }`;
const rate = (bytes: number) => `${(bytes * 8 / 1_000_000).toFixed(2)} Mbps`;

export type SystemUploadPoint = { occurredAtMs: number; txBytesPerSec: number };
type UploadSample = { occurredAtMs: number; system: number | null; volt: number | null; local: number | null; remote: number | null };
export function mergeUploadHistory(points: UploadPoint[], systemPoints: SystemUploadPoint[]): UploadSample[] {
  const samples = new Map<number, UploadSample>();
  const get = (time: number) => {
    const key = Number(time);
    if (!samples.has(key)) samples.set(key, { occurredAtMs: key, system: null, volt: null, local: null, remote: null });
    return samples.get(key)!;
  };
  for (const point of systemPoints) get(point.occurredAtMs).system = Number.isFinite(point.txBytesPerSec) ? Math.max(0, point.txBytesPerSec) : null;
  for (const point of points) {
    const sample = get(point.occurredAtMs);
    sample.local = Number.isFinite(point.localBytesPerSec) ? Math.max(0, point.localBytesPerSec) : null;
    sample.remote = Number.isFinite(point.remoteBytesPerSec) ? Math.max(0, point.remoteBytesPerSec) : null;
    sample.volt = sample.local == null || sample.remote == null ? null : sample.local + sample.remote;
  }
  return [...samples.values()].filter(point => Number.isFinite(point.occurredAtMs)).sort((a, b) => a.occurredAtMs - b.occurredAtMs);
}
const measuredRate = (bytes: number | null | undefined) => bytes == null ? t("Unavailable") : rate(bytes);

export function UploadGraph({ points, systemPoints = [] }: { points: UploadPoint[]; systemPoints?: SystemUploadPoint[] }) {
  const samples = mergeUploadHistory(points, systemPoints);
  const [focusedTime, setFocusedTime] = useState<number | null>(null);
  const chart = useRef<SVGSVGElement>(null);
  const [width, setWidth] = useState(980);
  const hasPoints = samples.length > 0;
  useEffect(() => {
    const node = chart.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(Math.max(280, Math.round(entry.contentRect.width))); });
    observer.observe(node);
    return () => observer.disconnect();
  }, [hasPoints]);
  const right = width - 16;
  const last = samples.at(-1);
  const focusedIndex = samples.findIndex(point => point.occurredAtMs === focusedTime);
  const current = samples[focusedIndex] ?? last;
  const maximum = Math.max(125_000, ...samples.flatMap(point => [point.system ?? 0, point.volt ?? 0])) * 1.15;
  const firstTime = samples[0]?.occurredAtMs ?? 0;
  const span = Math.max(60_000, (last?.occurredAtMs ?? 0) - firstTime);
  const x = (point: UploadSample) => 64 + (point.occurredAtMs - firstTime) / span * (right - 64);
  const y = (value: number) => 220 - value / maximum * 180;
  return <div className="upload-chart">
    <div className="chart-heading"><div><h3>{t("Server upload")}</h3><p>{t("Measured network activity")}</p></div>
      <div className="chart-legend"><span className="legend-system">{rich("System {rate}", { rate: <strong>{measuredRate(current?.system)}</strong> })}</span><span className="legend-volt">Volt <strong>{measuredRate(current?.volt)}</strong></span></div></div>
    {!hasPoints ? <div className="chart-empty">{t("Collecting upload samples. Your graph will appear shortly.")}</div> :
      <svg ref={chart} viewBox={`0 0 ${width} 266`} role="img" aria-label={t("Server upload: darker system traffic and lighter Volt traffic, in Mbps")} onPointerLeave={() => setFocusedTime(null)}>
        {[0, .5, 1].map(fraction => <g key={fraction}><line x1="64" x2={right} y1={y(maximum * fraction)} y2={y(maximum * fraction)} className="chart-grid" /><text x="54" y={y(maximum * fraction) + 4} textAnchor="end">{(maximum * fraction * 8 / 1_000_000).toFixed(1)}</text></g>)}
        <text x="10" y="18">{t("Mbps")}</text>
        {(["system", "volt"] as const).map(key => <g key={key}>{chartSegments(samples, point => point[key], x, y).map((line, index) => <polyline key={index} points={line} className={`chart-line chart-line--${key}`} />)}
          {samples.map(point => point[key] == null ? null : <circle key={point.occurredAtMs} cx={x(point)} cy={y(point[key])} r="2" className={`chart-dot-${key}`} />)}</g>)}
        {samples.map(point => <rect key={point.occurredAtMs} x={x(point) - 6} y="24" width="12" height="200" fill="transparent" onPointerEnter={() => setFocusedTime(point.occurredAtMs)}><title>{t("{time} · System {system} · Volt {volt}", { time: new Date(point.occurredAtMs).toLocaleTimeString(locale()), system: measuredRate(point.system), volt: measuredRate(point.volt) })}</title></rect>)}
        <text x="64" y="254">{new Date(firstTime).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}</text><text x={right} y="254" textAnchor="end">{new Date(last!.occurredAtMs).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}</text>
      </svg>}
    <p className="upload-breakdown">{rich("Volt traffic · Local {local} / Remote {remote}", { local: <strong>{measuredRate(current?.local)}</strong>, remote: <strong>{measuredRate(current?.remote)}</strong> })}</p>
    {hasPoints && <label className="chart-scrubber"><span>{focusedIndex < 0 ? t("Latest sample") : new Date(current!.occurredAtMs).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}</span><input aria-label={t("Explore upload history")} type="range" min="0" max={samples.length - 1} value={focusedIndex < 0 ? samples.length - 1 : focusedIndex} onChange={event => setFocusedTime(samples[Number(event.target.value)].occurredAtMs)} /></label>}
    <details className="chart-explanation"><summary>{t("About this graph")}</summary><p className="field-help">{t("System measures upload across the machine’s network interfaces, including other apps. Volt measures video and other HTTP data it sends to viewers, split below into local and remote connections. Lines are minute averages, not stacked. Localhost, virtual adapters and network overhead can make them differ. A local reverse proxy is counted as local.")}</p></details>
  </div>;
}

export function StreamingAnalytics({ children, systemUploadPoints = [], hours = 1, watchingOnly = false, canStop = false }: { canStop?: boolean; children?: ReactNode; systemUploadPoints?: SystemUploadPoint[]; hours?: number; watchingOnly?: boolean }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 10_000); return () => clearInterval(timer); }, []);
  const input = useMemo(() => ({ startMs: now - hours * 3_600_000, endMs: now }), [now, hours]);
  const [result, retry] = useQuery<{ uploadHistory: UploadPoint[]; viewingHistory: ViewingSession[]; viewerOverview: Viewer[] }>({ query: QUERY, variables: { input }, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  if (result.error && !result.data) return <div className="error-card" role="alert">{t("We couldn’t load streaming activity.")} <button className="secondary-button" onClick={() => retry({ requestPolicy: "network-only" })}>{t("Try again")}</button></div>;
  if (!result.data) return <Panel title={t("Streaming activity")}><AdminSkeleton label={t("Loading server activity…")} /></Panel>;
  const active = result.data.viewingHistory.filter(session => session.active);
  if (watchingOnly) return <ActiveStreams active={active} detailed canStop={canStop} onStopped={() => retry({ requestPolicy: "network-only" })} />;
  const latest = result.data.uploadHistory.at(-1);
  const viewers = result.data.viewerOverview;
  return <div className="streaming-analytics">
    {result.error && <p className="error-card" role="status">{t("Updates are temporarily unavailable. Showing the last received activity.")}</p>}
    <div className="summary-strip overview-summary"><StatTile label={t("Watching now")} value={viewers.reduce((sum, viewer) => sum + viewer.activeStreams, 0)} hint={active.length ? t("Streams playing") : t("Nothing playing")} /><StatTile label={t("People")} value={viewers.length} hint={t("Accounts on this server")} />
      <StatTile label={t("Plays")} value={viewers.reduce((sum, viewer) => sum + viewer.plays, 0)} hint={t("In all saved history")} /><StatTile label={t("Bandwidth")} value={latest ? rate(Number(latest.localBytesPerSec) + Number(latest.remoteBytesPerSec)) : "—"} hint={latest ? t("Sent to viewers in the last minute") : t("Waiting for upload data")} /></div>
    <ActiveStreams active={active} canStop={canStop} onStopped={() => retry({ requestPolicy: "network-only" })} />
    <div className="admin-monitor-grid"><UploadGraph points={result.data.uploadHistory} systemPoints={systemUploadPoints} />{children}</div>
  </div>;
}

function ActiveStreams({ active, detailed = false, canStop = false, onStopped }: { active: ViewingSession[]; detailed?: boolean; canStop?: boolean; onStopped: () => void }) {
  const [stopping, setStopping] = useState<ViewingSession | null>(null);
  const dialog = stopping && <StopStreamDialog session={stopping} onStopped={onStopped} onClose={() => setStopping(null)} />;
  const stopButton = (session: ViewingSession) => canStop && <button type="button" className="secondary-button stream-stop" aria-label={t("Stop {userName}’s stream", { userName: session.userName })} onClick={() => setStopping(session)}>{t("Stop")}</button>;
  const streams = <div className={detailed ? "active-streams admin-stream-grid" : "active-streams admin-stream-list"}>{active.length === 0 ? <div className="quiet-streams"><span aria-hidden="true">▷</span><div><strong>{t("All quiet right now")}</strong><p className="muted-copy">{t("When someone presses play, you’ll see them here.")}</p></div></div> : active.map(session =>
      <article className="stream-card" key={session.id}><div className="stream-card-top"><span className="viewer-avatar">{session.userName.slice(0, 1)}</span><div><strong>{session.userName}</strong><p>{session.deviceName} · {platformName(session.platform)}</p></div><StatusChip tone="good">{stateName(session)}</StatusChip></div>
        <h3>{session.title}</h3><div className="stream-progress"><span style={{ width: `${session.runtimeMs ? Math.min(100, session.positionMs / session.runtimeMs * 100) : 0}%` }} /></div><div className="stream-caption"><span>{formatDurationMs(session.positionMs)} / {formatDurationMs(session.runtimeMs)}</span><span>{playbackName(session.mode)}</span></div>{detailed && <dl className="stream-facts"><div><dt>{t("Device")}</dt><dd>{session.deviceName}</dd></div><div><dt>{t("Platform")}</dt><dd>{platformName(session.platform)}</dd></div><div><dt>{t("Stream")}</dt><dd>{playbackName(session.mode)}</dd></div><div><dt>{t("Started")}</dt><dd>{new Date(Number(session.startedAtMs)).toLocaleTimeString(locale())}</dd></div></dl>}{stopButton(session)}</article>)}</div>;
  return detailed ? <>{streams}{dialog}</> : <Panel title={t("Watching now")}>{streams}{dialog}</Panel>;
}
