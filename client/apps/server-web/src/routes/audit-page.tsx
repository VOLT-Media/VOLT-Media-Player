import { AdminSkeleton } from "../ui";
import { useDeferredValue, useEffect, useState } from "react";
import { useQuery } from "urql";

import { useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError } from "../session";
import { EmptyCatalogState, PageSection, Panel, StatusChip, formatTimestamp } from "../ui";

const AUDIT_LOG_QUERY = `
  query LoadAuditLog($filter: AuditLogFilterInput, $page: ConnectionPageInput) {
    auditLog(filter: $filter, page: $page) {
      totalCount
      nodes {
        eventSequence
        eventTopic
        occurredAtMs
        category
        action
        outcome
        origin
        summaryJson
      }
    }
  }
`;

type AuditEntry = {
  eventSequence: number;
  eventTopic: string;
  occurredAtMs: number;
  category: string;
  action: string;
  outcome: string;
  origin: string;
  summaryJson: Record<string, unknown> | null;
};

type AuditLogData = {
  auditLog: {
    totalCount: number;
    nodes: AuditEntry[];
  };
};

function summarizeAuditPayload(value: Record<string, unknown> | null): string {
  if (!value) {
    return "No structured summary";
  }
  return Object.entries(value)
    .slice(0, 3)
    .map(([key, entryValue]) => `${key}: ${String(entryValue)}`)
    .join(" · ");
}

export function AuditPage() {
  const [category, setCategory] = useState("");
  const [origin, setOrigin] = useState("");
  const [offset, setOffset] = useState(0);
  const deferredCategory = useDeferredValue(category);
  const deferredOrigin = useDeferredValue(origin);
  const page = { limit: 50, offset };

  useEffect(() => {
    setOffset(0);
  }, [deferredCategory, deferredOrigin]);

  const [result, reexecute] = useQuery<AuditLogData>({
    query: AUDIT_LOG_QUERY,
    variables: {
      filter: {
        ...(deferredCategory ? { category: deferredCategory } : {}),
        ...(deferredOrigin ? { origin: deferredOrigin } : {}),
      },
      page,
    },
    requestPolicy: "network-only",
  });

  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["audit"], reexecute);

  const totalCount = result.data?.auditLog.totalCount ?? 0;
  const entries = result.data?.auditLog.nodes ?? [];

  return (
    <PageSection
      title="Activity log"
      description="Review server activity and account changes. Filter by category or where an action started."
    >
      {result.error ? <div className="error-card" role="alert">Activity could not be loaded. {result.error.message}</div> : null}
      <div className="filter-row">
        <select aria-label="Activity category" value={category} onChange={(event) => setCategory(event.target.value)}>
          <option value="">All categories</option>
          <option value="OPERATIONS">Server</option>
          <option value="SECURITY">Security</option>
          <option value="IDENTITY">Accounts</option>
          <option value="LIBRARY">Library</option>
        </select>
        <select aria-label="Activity origin" value={origin} onChange={(event) => setOrigin(event.target.value)}>
          <option value="">All origins</option>
          <option value="GRAPHQL">Apps & browsers</option>
          <option value="CLI">Command line</option>
          <option value="SYSTEM">System</option>
        </select>
        <StatusChip tone="neutral">
          {entries.length ? offset + 1 : 0}-{Math.min(offset + entries.length, totalCount)} of {totalCount}
        </StatusChip>
      </div>

      <Panel title="Recent activity">
        {result.fetching && !result.data ? <AdminSkeleton label="Loading activity…" /> : result.error && !result.data ? null : entries.length === 0 ? (
          <EmptyCatalogState
            title="No activity found"
            body="Try a broader filter. New server activity will appear here."
          />
        ) : (
          <>
            <div className="table-shell">
              <table className="responsive-table" role="table">
                <thead role="rowgroup">
                  <tr role="row">
                    <th role="columnheader" scope="col">Action</th>
                    <th role="columnheader" scope="col">Category</th>
                    <th role="columnheader" scope="col">Outcome</th>
                    <th role="columnheader" scope="col">Origin</th>
                    <th role="columnheader" scope="col">Occurred</th>
                    <th role="columnheader" scope="col">Summary</th>
                  </tr>
                </thead>
                <tbody role="rowgroup">
                  {entries.map((entry) => (
                    <tr role="row" key={`${entry.eventSequence}-${entry.action}`}>
                      <td role="cell" data-label="Action">
                        <div className="table-stack">
                          <strong>{entry.action}</strong>
                          <span>{entry.eventTopic}</span>
                        </div>
                      </td>
                      <td role="cell" data-label="Category">{entry.category}</td>
                      <td role="cell" data-label="Outcome">{entry.outcome}</td>
                      <td role="cell" data-label="Origin">{entry.origin}</td>
                      <td role="cell" data-label="Occurred">{formatTimestamp(entry.occurredAtMs)}</td>
                      <td role="cell" data-label="Summary">{summarizeAuditPayload(entry.summaryJson)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <div className="pagination-row">
              <button
                className="secondary-button"
                disabled={offset === 0}
                onClick={() => setOffset((current) => Math.max(0, current - page.limit))}
                type="button"
              >
                Previous
              </button>
              <button
                className="secondary-button"
                disabled={offset + page.limit >= totalCount}
                onClick={() => setOffset((current) => current + page.limit)}
                type="button"
              >
                Next
              </button>
            </div>
          </>
        )}
      </Panel>
    </PageSection>
  );
}
