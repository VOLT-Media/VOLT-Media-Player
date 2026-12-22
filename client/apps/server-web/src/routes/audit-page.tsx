import { useMemo } from "react";
import { useSearchParams } from "react-router-dom";
import { useQuery } from "urql";
import type { AuthSnapshot } from "@volt/web-foundation";

import { activityNote, activitySentence, type ActivityEntry } from "../activity-sentences";
import { useReexecuteOnInvalidation } from "../invalidation";
import { canManageUsers } from "../permissions";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, KeyValueList, PageSection, StatusChip, formatTimestamp } from "../ui";

const PAGE_SIZE = 50;
const ACTIVITY_QUERY = `
  query ActivityLog($filter: AuditLogFilterInput, $page: ConnectionPageInput) {
    auditLog(filter: $filter, page: $page) {
      totalCount
      nodes {
        eventSequence occurredAtMs action outcome origin
        actor { userId isSystem requestIsRemote }
        actorName deviceName resourceName targetName
        resource { kind id }
        target { kind id }
        summaryJson
      }
    }
  }
`;
const PEOPLE_QUERY = "query ActivityPeople { users { id displayName username } }";

type Entry = ActivityEntry & {
  eventSequence: number;
  occurredAtMs: number | string;
  actor: ActivityEntry["actor"] & { requestIsRemote: boolean };
};
type Person = { id: string; displayName: string; username: string };

const kinds = [
  ["SIGN_INS", "Sign-ins and devices"],
  ["PEOPLE", "People"],
  ["LIBRARIES", "Libraries and titles"],
  ["WATCHING", "Watching"],
  ["SERVER", "Server"],
] as const;

const origins: Record<string, string> = {
  GRAPHQL: "A VOLT app or browser", HTTP: "Another app", CLI: "The server’s command line", SYSTEM: "The server itself",
};

function dayLabel(value: number | string): string {
  const date = new Date(Number(value));
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(date).setHours(0, 0, 0, 0)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  const sameYear = date.getFullYear() === new Date().getFullYear();
  return date.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long", ...(sameYear ? {} : { year: "numeric" }) });
}

function groupByDay(entries: Entry[]): Array<{ day: string; entries: Entry[] }> {
  const groups: Array<{ day: string; entries: Entry[] }> = [];
  for (const entry of entries) {
    const day = dayLabel(entry.occurredAtMs);
    if (groups.at(-1)?.day === day) groups.at(-1)!.entries.push(entry);
    else groups.push({ day, entries: [entry] });
  }
  return groups;
}

function ActivityRow({ entry }: { entry: Entry }) {
  const note = activityNote(entry);
  const at = new Date(Number(entry.occurredAtMs));
  return <li className="activity-entry">
    <time dateTime={at.toISOString()}>{at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</time>
    <div>
      <p>{activitySentence(entry)}{" "}
        {entry.outcome === "FAILED" && <StatusChip tone="bad">Didn’t work</StatusChip>}
        {entry.outcome === "DENIED" && <StatusChip tone="warn">Not allowed</StatusChip>}</p>
      {note && <p className="muted-copy">{note}</p>}
      <details>
        <summary>Details</summary>
        <KeyValueList items={[
          { label: "When", value: formatTimestamp(entry.occurredAtMs) },
          { label: "From", value: `${origins[entry.origin] ?? entry.origin}${entry.actor.requestIsRemote ? ", away from home" : ""}` },
          ...(entry.deviceName ? [{ label: "Device", value: entry.deviceName }] : []),
          { label: "Code", value: <code>{entry.action}</code> },
        ]} />
      </details>
    </div>
  </li>;
}

export function AuditPage({ auth }: { auth: AuthSnapshot }) {
  const [search, setSearch] = useSearchParams();
  const person = search.get("person") ?? "";
  const kind = kinds.find(([value]) => value === search.get("type"))?.[0] ?? "";
  const routine = search.get("all") === "1";
  const offset = Math.max(0, Math.floor(Number(search.get("from")) || 0));
  const choosePerson = canManageUsers(auth);

  const change = (name: string, value: string) => setSearch((current) => {
    const next = new URLSearchParams(current);
    if (value) next.set(name, value); else next.delete(name);
    if (name !== "from") next.delete("from");
    return next;
  }, { replace: name !== "from" });

  const variables = useMemo(() => ({
    filter: { hideRoutine: !routine, ...(person ? { involvesUserId: person } : {}), ...(kind ? { kind } : {}) },
    page: { limit: PAGE_SIZE, offset },
  }), [routine, person, kind, offset]);
  const [result, reexecute] = useQuery<{ auditLog: { totalCount: number; nodes: Entry[] } }>({
    query: ACTIVITY_QUERY, variables, requestPolicy: "network-only",
  });
  const [people] = useQuery<{ users: Person[] }>({ query: PEOPLE_QUERY, pause: !choosePerson });

  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["audit"], reexecute);

  const total = Number(result.data?.auditLog.totalCount ?? 0);
  const entries = result.data?.auditLog.nodes ?? [];
  const filtered = !!person || !!kind;

  return <PageSection title="Activity log" description="Who did what on this server, newest first.">
    {result.error && <div className="error-card" role="alert">Activity could not be loaded. {result.error.message}</div>}
    <div className="activity-filters">
      {choosePerson && <label>Person<select value={person} onChange={(event) => change("person", event.target.value)}>
        <option value="">Everyone</option>
        {people.data?.users.map((user) => <option key={user.id} value={user.id}>{user.displayName || user.username}</option>)}
      </select></label>}
      <label>Type<select value={kind} onChange={(event) => change("type", event.target.value)}>
        <option value="">Everything</option>
        {kinds.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
      </select></label>
      <label className="choice-row">
        <input type="checkbox" checked={routine} onChange={(event) => change("all", event.target.checked ? "1" : "")} />
        <span><strong>Show background activity</strong><small>Renewed sign-ins and work VOLT does by itself.</small></span>
      </label>
    </div>

    {!result.data ? !result.error && <AdminSkeleton label="Loading activity…" />
      : entries.length === 0
        ? <EmptyCatalogState title={filtered ? "Nothing matches" : "Nothing here yet"}
            body={filtered ? "Choose another person or type." : "Sign-ins, changes and playback will appear here."} />
        : <div className="activity-days" aria-busy={result.fetching}>{groupByDay(entries).map(({ day, entries: rows }) => <section key={day} aria-label={day}>
            <h2>{day}</h2>
            <ul className="activity-entries">{rows.map((entry) => <ActivityRow key={entry.eventSequence} entry={entry} />)}</ul>
          </section>)}</div>}

    {(offset > 0 || total > PAGE_SIZE) && <div className="pagination-row">
      <button type="button" className="secondary-button" disabled={offset === 0}
        onClick={() => change("from", offset > PAGE_SIZE ? String(offset - PAGE_SIZE) : "")}>Newer</button>
      {entries.length > 0 && <span>{(offset + 1).toLocaleString()} to {(offset + entries.length).toLocaleString()} of {total.toLocaleString()}</span>}
      <button type="button" className="secondary-button" disabled={offset + PAGE_SIZE >= total}
        onClick={() => change("from", String(offset + PAGE_SIZE))}>Older</button>
    </div>}
  </PageSection>;
}
