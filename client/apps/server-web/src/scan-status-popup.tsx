import { t } from "@volt/web-foundation";
import { useEffect } from "react";
import { useQuery } from "urql";

import { subscribeToGraphql } from "./graphql";
import { useSession } from "./session";
import "./scan-status-popup.css";

const SCAN_JOB_PREFIX = "library.scan_root.";
const ACTIVE_SCAN_QUERY = `
  query AdminActiveLibraryScans {
    libraryRoots { name scanJobId }
    queued: jobRuns(filter: { state: QUEUED }, page: { limit: 100 }) {
      nodes { ...ScanProgress }
    }
    running: jobRuns(filter: { state: RUNNING }, page: { limit: 100 }) {
      nodes { ...ScanProgress }
    }
    cancelling: jobRuns(filter: { state: CANCEL_REQUESTED }, page: { limit: 100 }) {
      nodes { ...ScanProgress }
    }
  }

  fragment ScanProgress on JobRunType {
    id
    jobId
    state
    progressPercent
    progressMessage
  }
`;

type ScanRun = {
  id: string;
  jobId: string;
  state: "QUEUED" | "RUNNING" | "CANCEL_REQUESTED";
  progressPercent: number | null;
  progressMessage: string | null;
};

type ScanSnapshot = {
  libraryRoots: Array<{ name: string; scanJobId: string }>;
  queued: { nodes: ScanRun[] };
  running: { nodes: ScanRun[] };
  cancelling: { nodes: ScanRun[] };
};

export function ScanStatusPopup() {
  const { auth, endpoint } = useSession();
  const [result, refresh] = useQuery<ScanSnapshot>({
    query: ACTIVE_SCAN_QUERY,
    requestPolicy: "network-only",
  });

  useEffect(() => {
    const accessToken = auth.access_token;
    if (!accessToken) return;

    let pending: number | undefined;
    const refreshScans = () => refresh({ requestPolicy: "network-only" });
    // Keep status accurate even when websocket updates are unavailable.
    const interval = window.setInterval(refreshScans, 6000);
    const unsubscribe = subscribeToGraphql<{ jobEvents?: { job: { id: string } } }>(
      endpoint,
      accessToken,
      { query: "subscription AdminLibraryScanEvents { jobEvents { job { id } } }" },
      {
        next: ({ jobEvents }) => {
          if (!jobEvents?.job.id.startsWith(SCAN_JOB_PREFIX) || pending !== undefined) return;
          pending = window.setTimeout(() => {
            pending = undefined;
            refreshScans();
          }, 250);
        },
      },
    );

    return () => {
      unsubscribe();
      window.clearInterval(interval);
      window.clearTimeout(pending);
    };
  }, [auth.access_token, endpoint, refresh]);

  return <ScanStatusPanel snapshot={result.data} />;
}

export function ScanStatusPanel({ snapshot }: { snapshot?: ScanSnapshot }) {
  const names = new Map(
    snapshot?.libraryRoots?.map((root) => [root.scanJobId, root.name]),
  );
  const active = new Map<string, ScanRun>();
  for (const run of [
    ...(snapshot?.queued?.nodes ?? []),
    ...(snapshot?.running?.nodes ?? []),
    ...(snapshot?.cancelling?.nodes ?? []),
  ]) {
    if (run.jobId.startsWith(SCAN_JOB_PREFIX)) active.set(run.id, run);
  }

  if (active.size === 0) return null;

  return (
    <aside className="scan-status-popup" aria-label={t("Library scans")} aria-live="polite">
      <strong>{t("Library scans")}</strong>
      <ul>
        {Array.from(active.values(), (run) => {
          const name = names.get(run.jobId) ?? t("Library");
          const percent = run.progressPercent !== null && Number.isFinite(run.progressPercent)
            ? Math.min(100, Math.max(0, run.progressPercent))
            : undefined;
          const label = run.state === "QUEUED" ? t("Queued")
            : run.state === "CANCEL_REQUESTED" ? t("Cancelling")
            : t("Scanning");
          return (
            <li key={run.id}>
              <div className="scan-status-heading">
                <span>{name}</span>
                <span>{label}{percent === undefined ? "" : ` · ${Math.round(percent)}%`}</span>
              </div>
              {run.state === "RUNNING" && (
                <progress max={100} value={percent} aria-label={t("Scan progress for {name}", { name })} />
              )}
              {run.progressMessage && <small>{run.progressMessage}</small>}
            </li>
          );
        })}
      </ul>
    </aside>
  );
}
