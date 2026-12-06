import type { DataDomain } from "@volt/web-foundation";
import { useQuery, type AnyVariables } from "urql";

import { useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError } from "../session";
import {
  KeyValueList,
  StatusChip,
  formatJsonSummary,
  formatTimestamp,
} from "../ui";

const JOB_RUNS_QUERY = `
  query LibraryJobRuns($jobId: String!) {
    jobRuns(filter: { jobId: $jobId }, page: { limit: 4, offset: 0 }) {
      nodes {
        id
        state
        queuedAtMs
        startedAtMs
        finishedAtMs
        progressPercent
        progressMessage
        resultSummaryJson
        errorCode
        errorMessage
        supportsCancellation
      }
    }
  }
`;

type JobRun = {
  id: string;
  state: string;
  queuedAtMs: number;
  startedAtMs: number | null;
  finishedAtMs: number | null;
  progressPercent: number | null;
  progressMessage: string | null;
  resultSummaryJson: Record<string, unknown> | null;
  errorCode: string | null;
  errorMessage: string | null;
  supportsCancellation: boolean;
};

export type JobDefinition = {
  id: string;
  displayName: string;
  description: string | null;
  enabled: boolean;
  deferredUntilMs: number | null;
  nextRunAtMs: number | null;
  lastRunId: string | null;
  lastRunState: string | null;
  lastRunStartedAtMs: number | null;
  lastRunFinishedAtMs: number | null;
  lastRunErrorCode: string | null;
  supportsCancellation: boolean;
  registrationState: string;
};

type MutateJob = <TData, TVariables extends AnyVariables>(
  query: string,
  variables: TVariables,
  domains: DataDomain[],
) => Promise<TData>;

function statusTone(value: string): "good" | "warn" | "bad" | "accent" | "neutral" {
  switch (value) {
    case "READY":
    case "COMPLETE":
    case "RESOLVED":
    case "AVAILABLE":
    case "SUCCEEDED":
      return "good";
    case "FAILED":
    case "UNAVAILABLE":
      return "bad";
    case "RUNNING":
      return "accent";
    case "PENDING":
    case "DISCOVERED":
    case "QUEUED":
    case "CANCEL_REQUESTED":
      return "warn";
    default:
      return "neutral";
  }
}

export function PipelineJobCard({
  job,
  canManage,
  onMutate,
}: {
  job: JobDefinition;
  canManage: boolean;
  onMutate: MutateJob;
}) {
  const [result, reexecute] = useQuery<{ jobRuns: { nodes: JobRun[] } }>({
    query: JOB_RUNS_QUERY,
    variables: { jobId: job.id },
    requestPolicy: "network-only",
  });

  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["jobs"], reexecute);

  const runs = result.data?.jobRuns.nodes ?? [];
  const activeRun =
    runs.find((run) => ["QUEUED", "RUNNING", "CANCEL_REQUESTED"].includes(run.state)) ?? null;

  return (
    <article className="pipeline-job-card">
      <div className="pipeline-job-card__header">
        <div>
          <strong>{job.displayName}</strong>
          <span>{job.description ?? job.id}</span>
        </div>
        <StatusChip tone={job.enabled ? "good" : "warn"}>
          {job.enabled ? "enabled" : "disabled"}
        </StatusChip>
      </div>

      <KeyValueList
        items={[
          { label: "Registration", value: job.registrationState.toLowerCase() },
          { label: "Next run", value: formatTimestamp(job.nextRunAtMs) },
          { label: "Last state", value: job.lastRunState?.toLowerCase() ?? "No runs yet" },
          { label: "Last finished", value: formatTimestamp(job.lastRunFinishedAtMs) },
          { label: "Last error", value: job.lastRunErrorCode ?? "No recorded error" },
          { label: "Deferred until", value: formatTimestamp(job.deferredUntilMs) },
        ]}
      />

      {activeRun ? (
        <div className="job-run-banner">
          <StatusChip tone={activeRun.state === "RUNNING" ? "accent" : "warn"}>
            {activeRun.state.toLowerCase()}
          </StatusChip>
          <span>
            {activeRun.progressMessage ?? "Awaiting progress details"}
            {activeRun.progressPercent != null
              ? ` · ${activeRun.progressPercent.toFixed(0)}%`
              : ""}
          </span>
        </div>
      ) : null}

      {canManage ? (
        <div className="job-action-row">
          <button
            className="secondary-button"
            onClick={() =>
              void onMutate(
                `
                  mutation RunJobNow($id: String!) {
                    runJobNow(id: $id) {
                      disposition
                    }
                  }
                `,
                { id: job.id },
                ["jobs", "audit", "library"],
              )
            }
            type="button"
          >
            Run now
          </button>
          <button
            className="secondary-button"
            onClick={() =>
              void onMutate(
                job.enabled
                  ? `
                      mutation DisableJob($id: String!) {
                        disableJob(id: $id) {
                          id
                        }
                      }
                    `
                  : `
                      mutation EnableJob($id: String!) {
                        enableJob(id: $id) {
                          id
                        }
                      }
                    `,
                { id: job.id },
                ["jobs", "audit", "library"],
              )
            }
            type="button"
          >
            {job.enabled ? "Disable" : "Enable"}
          </button>
          <button
            className="secondary-button"
            onClick={() =>
              void onMutate(
                `
                  mutation DeferJob($input: DeferJobInputType!) {
                    deferJob(input: $input) {
                      id
                    }
                  }
                `,
                {
                  input: {
                    id: job.id,
                    untilMs: Date.now() + 60 * 60 * 1000,
                  },
                },
                ["jobs", "audit", "library"],
              )
            }
            type="button"
          >
            Defer 1h
          </button>
          {job.deferredUntilMs ? (
            <button
              className="secondary-button"
              onClick={() =>
                void onMutate(
                  `
                    mutation ClearJobDeferral($id: String!) {
                      clearJobDeferral(id: $id) {
                        id
                      }
                    }
                  `,
                  { id: job.id },
                  ["jobs", "audit", "library"],
                )
              }
              type="button"
            >
              Clear deferral
            </button>
          ) : null}
          {activeRun?.supportsCancellation ? (
            <button
              className="secondary-button"
              onClick={() =>
                void onMutate(
                  `
                    mutation CancelJobRun($id: String!) {
                      cancelJobRun(id: $id) {
                        id
                      }
                    }
                  `,
                  { id: activeRun.id },
                  ["jobs", "audit", "library"],
                )
              }
              type="button"
            >
              Cancel run
            </button>
          ) : null}
        </div>
      ) : null}

      <div className="job-run-list">
        {runs.map((run) => (
          <details key={run.id} className="job-run-details">
            <summary>
              <div className="job-run-summary">
                <StatusChip tone={statusTone(run.state)}>{run.state.toLowerCase()}</StatusChip>
                <span>{formatTimestamp(run.finishedAtMs ?? run.startedAtMs ?? run.queuedAtMs)}</span>
              </div>
            </summary>
            <KeyValueList
              items={[
                { label: "Queued", value: formatTimestamp(run.queuedAtMs) },
                { label: "Started", value: formatTimestamp(run.startedAtMs) },
                { label: "Finished", value: formatTimestamp(run.finishedAtMs) },
                {
                  label: "Progress",
                  value:
                    run.progressPercent != null
                      ? `${run.progressPercent.toFixed(0)}% · ${run.progressMessage ?? "No message"}`
                      : run.progressMessage ?? "No progress reported",
                },
                { label: "Error code", value: run.errorCode ?? "No error code" },
                { label: "Error message", value: run.errorMessage ?? "No error message" },
              ]}
            />
            <pre>{formatJsonSummary(run.resultSummaryJson)}</pre>
          </details>
        ))}
      </div>
    </article>
  );
}
