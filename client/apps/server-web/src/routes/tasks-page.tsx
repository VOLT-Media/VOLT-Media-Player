import { useEffect, useMemo, useState } from "react";
import { useQuery } from "urql";
import type { AuthSnapshot } from "@volt/web-foundation";

import { useAdminMutation } from "../admin-mutation";
import { useJobEvents, useReexecuteOnInvalidation } from "../invalidation";
import { canManageOperations } from "../permissions";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, StatusChip } from "../ui";

export type Task = {
  id: string; displayName: string; description: string | null; enabled: boolean; nextRunAtMs: string | null;
  lastRunState: string | null; lastRunFinishedAtMs: string | null; lastRunStartedAtMs: string | null; lastRunErrorCode: string | null; supportsCancellation: boolean;
};
export type TaskRun = { id: string; jobId: string; state: string; progressPercent: number | null; progressMessage: string | null; supportsCancellation: boolean };

const SCAN_PREFIX = "library.scan_root.";
const RUN_FIELDS = "nodes { id jobId state progressPercent progressMessage supportsCancellation }";
const TASKS_QUERY = `query ServerTasks {
  jobs(filter: { ownerKind: FIRST_PARTY }, page: { limit: 100, offset: 0 }) { nodes {
    id displayName description enabled nextRunAtMs lastRunState lastRunStartedAtMs lastRunFinishedAtMs lastRunErrorCode supportsCancellation
  } }
  queued: jobRuns(filter: { state: QUEUED }, page: { limit: 100 }) { ${RUN_FIELDS} }
  running: jobRuns(filter: { state: RUNNING }, page: { limit: 100 }) { ${RUN_FIELDS} }
  cancelling: jobRuns(filter: { state: CANCEL_REQUESTED }, page: { limit: 100 }) { ${RUN_FIELDS} }
}`;
const LAST_ERRORS_QUERY = `query TaskErrors($jobId: String!) { jobRuns(filter: { jobId: $jobId }, page: { limit: 5, offset: 0 }) {
  nodes { id state queuedAtMs startedAtMs finishedAtMs errorCode errorMessage } } }`;

type TaskData = { jobs: { nodes: Task[] }; queued: { nodes: TaskRun[] }; running: { nodes: TaskRun[] }; cancelling: { nodes: TaskRun[] } };

/** Plain words for the built-in jobs. Anything newer shows the server's own text. */
const wording: Record<string, { name: string; help: string }> = {
  "library.probe_pending_sources": { name: "Check new files", help: "Reads each new file to find its length, quality, audio and subtitles." },
  "library.resolve_pending_metadata": { name: "Match titles", help: "Works out which film or episode each new file is." },
  "library.hydrate_metadata": { name: "Refresh details and artwork", help: "Keeps descriptions, cast and pictures up to date." },
  "artifacts.derive_pending_seek_artifacts": { name: "Prepare fast seeking", help: "Lets people jump around a video without waiting." },
  "artifacts.derive_pending_subtitles": { name: "Prepare subtitles", help: "Turns subtitles into a form every device can show." },
  "artifacts.derive_pending_trickplay_artifacts": { name: "Make preview pictures", help: "The small pictures shown while someone drags the seek bar." },
  "recommendations.learn": { name: "Update recommendations", help: "Learns from what people watch to suggest what’s next." },
  "search.rebuild_global": { name: "Rebuild search", help: "Run this if search is missing something you know is there." },
  "operations.event_log_prune": { name: "Clear old activity", help: "Removes old entries from the activity log once a day." },
};
export function taskWording(task: Pick<Task, "id" | "displayName" | "description">): { name: string; help: string | null } {
  if (task.id.startsWith(SCAN_PREFIX)) return { name: `Scan ${task.displayName.replace(/^Scan Library Root:\s*/i, "")}`, help: "Looks for new, changed and removed files." };
  return wording[task.id] ?? { name: task.displayName, help: task.description };
}

function whenLabel(value: string | null): string {
  const date = new Date(Number(value));
  const time = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const days = Math.round((new Date(date).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86_400_000);
  if (days === 0) return `today at ${time}`;
  if (days === 1) return `tomorrow at ${time}`;
  if (days === -1) return `yesterday at ${time}`;
  return `${date.toLocaleDateString([], { day: "numeric", month: "short" })} at ${time}`;
}

const outcomes: Record<string, { label: string; tone: "good" | "bad" | "warn" | "accent" | "neutral" }> = {
  SUCCEEDED: { label: "Worked", tone: "good" }, FAILED: { label: "Failed", tone: "bad" }, CANCELLED: { label: "Stopped", tone: "neutral" }, CANCELED: { label: "Stopped", tone: "neutral" },
  RUNNING: { label: "Running", tone: "accent" }, QUEUED: { label: "Waiting to start", tone: "warn" }, CANCEL_REQUESTED: { label: "Stopping", tone: "warn" },
};
const outcome = (state: string) => outcomes[state] ?? { label: state.charAt(0) + state.slice(1).toLowerCase().replaceAll("_", " "), tone: "neutral" as const };

function RecentRuns({ jobId }: { jobId: string }) {
  const [result, refresh] = useQuery<{ jobRuns: { nodes: Array<{ id: string; state: string; queuedAtMs: string; startedAtMs: string | null; finishedAtMs: string | null; errorCode: string | null; errorMessage: string | null }> } }>({
    query: LAST_ERRORS_QUERY, variables: { jobId }, requestPolicy: "network-only",
  });
  useReexecuteOnInvalidation(["jobs"], refresh);
  if (result.error) return <p role="alert">{result.error.message}</p>;
  if (!result.data) return <p role="status">Loading…</p>;
  const runs = result.data.jobRuns.nodes;
  if (!runs.length) return <p className="muted-copy">It hasn’t run yet.</p>;
  return <ul className="task-runs">{runs.map(run => <li key={run.id}><StatusChip tone={outcome(run.state).tone}>{outcome(run.state).label}</StatusChip>
    <span>{whenLabel(run.finishedAtMs ?? run.startedAtMs ?? run.queuedAtMs)}</span>{(run.errorMessage || run.errorCode) && <small>{run.errorMessage ?? run.errorCode}</small>}</li>)}</ul>;
}

function TaskRow({ task, run, canManage }: { task: Task; run?: TaskRun; canManage: boolean }) {
  const change = useAdminMutation();
  const { name, help } = taskWording(task);
  const [history, setHistory] = useState(false);
  const act = (query: string, id: string) => void change.run(query, { id }, ["jobs", "audit", "library"]);
  const last = task.lastRunFinishedAtMs ?? task.lastRunStartedAtMs;
  const failed = !run && task.lastRunState === "FAILED";
  return <li className="task-row" data-off={!task.enabled}>
    <div className="task-row__main">
      <strong>{name}</strong>
      {help && <p>{help}</p>}
      {run ? <div className="task-progress"><StatusChip tone={outcome(run.state).tone}>{outcome(run.state).label}{run.progressPercent != null ? ` · ${Math.round(run.progressPercent)}%` : ""}</StatusChip>
        {run.state === "RUNNING" && <progress max={100} value={run.progressPercent ?? undefined} aria-label={`Progress of ${name}`} />}
        {run.progressMessage && <small>{run.progressMessage}</small>}</div>
        : <p className="task-row__times">{!task.enabled ? "Turned off" : task.nextRunAtMs ? `Next: ${whenLabel(task.nextRunAtMs)}` : "Runs when needed"}
          {last ? ` · Last: ${whenLabel(last)}` : " · Hasn’t run yet"}{failed && <StatusChip tone="bad">Failed</StatusChip>}</p>}
      {change.error && <p className="error-card" role="alert">{change.error}</p>}
      <details className="task-history" onToggle={event => setHistory(event.currentTarget.open)}><summary>Recent runs</summary>{history && <RecentRuns jobId={task.id} />}</details>
    </div>
    {canManage && <div className="row-actions">
      {run ? run.supportsCancellation && run.state !== "CANCEL_REQUESTED" && <button type="button" className="secondary-button" disabled={change.busy} aria-label={`Stop ${name}`}
        onClick={() => act("mutation CancelJobRun($id: String!) { cancelJobRun(id: $id) { id } }", run.id)}>Stop</button>
        : task.enabled && <button type="button" className="secondary-button" disabled={change.busy} aria-label={`Run ${name} now`}
          onClick={() => act("mutation RunJobNow($id: String!) { runJobNow(id: $id) { disposition } }", task.id)}>{change.busy ? "Starting…" : "Run now"}</button>}
      <button type="button" className="text-button" disabled={change.busy} aria-label={`Turn ${task.enabled ? "off" : "on"} ${name}`}
        onClick={() => act(task.enabled ? "mutation DisableJob($id: String!) { disableJob(id: $id) { id } }" : "mutation EnableJob($id: String!) { enableJob(id: $id) { id } }", task.id)}>{task.enabled ? "Turn off" : "Turn on"}</button>
    </div>}
  </li>;
}

export function TasksPage({ auth }: { auth: AuthSnapshot }) {
  const [result, refresh] = useQuery<TaskData>({ query: TASKS_QUERY, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["jobs"], refresh);
  const tasks = result.data?.jobs.nodes ?? [];
  useJobEvents(useMemo(() => tasks.map(task => task.id), [result.data]));
  const active = new Map([...(result.data?.queued.nodes ?? []), ...(result.data?.running.nodes ?? []), ...(result.data?.cancelling.nodes ?? [])].map(run => [run.jobId, run]));
  const busy = active.size > 0;
  useEffect(() => {
    if (!busy) return;
    // Progress is only pushed now and then, so keep the bar moving.
    const timer = window.setInterval(() => refresh({ requestPolicy: "network-only" }), 5000);
    return () => window.clearInterval(timer);
  }, [busy, refresh]);
  const groups = [
    { title: "Happening now", tasks: tasks.filter(task => active.has(task.id)) },
    { title: "Library scans", tasks: tasks.filter(task => !active.has(task.id) && task.id.startsWith(SCAN_PREFIX)) },
    { title: "Upkeep", tasks: tasks.filter(task => !active.has(task.id) && !task.id.startsWith(SCAN_PREFIX)) },
  ];
  return <PageSection title="Tasks" description="Work VOLT does in the background, like scanning libraries and tidying up.">
    {result.error && <div className="error-card" role="alert">{result.error.message}</div>}
    {!result.data ? !result.error && <AdminSkeleton label="Loading tasks…" /> : !tasks.length ? <EmptyCatalogState title="No tasks yet" body="Tasks appear here once a library is added." /> :
      groups.filter(group => group.tasks.length).map(group => <section className="task-group" key={group.title} aria-label={group.title}><h2>{group.title}</h2>
        <ul>{group.tasks.map(task => <TaskRow key={task.id} task={task} run={active.get(task.id)} canManage={canManageOperations(auth)} />)}</ul></section>)}
  </PageSection>;
}
