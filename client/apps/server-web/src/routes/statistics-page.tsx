import { useMemo, useState } from "react";
import { useQuery } from "urql";

import { useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, PageSection, Panel, StatTile } from "../ui";
import { platformName, playbackName } from "./viewer-overview";

type Day = { startMs: number; plays: number; watchedMs: number };
type Entry = { key: string; label: string; plays: number; watchedMs: number; viewers: number };
export type PlayStatistics = {
  totalPlays: number; totalWatchedMs: number; days: Day[]; titles: Entry[]; users: Entry[]; platforms: Entry[]; methods: Entry[];
};
type Measure = "plays" | "watchedMs";

const QUERY = `query PlayStatistics($days: Int!, $offset: Int!) { playStatistics(days: $days, utcOffsetMinutes: $offset) }`;
const RANGES = [[7, "7 days"], [30, "30 days"], [90, "90 days"], [365, "12 months"]] as const;
const HOUR_MS = 3_600_000;

export function watchTimeLabel(milliseconds: number): string {
  const minutes = Math.round(milliseconds / 60_000);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return hours >= 100 || minutes % 60 === 0 ? `${hours.toLocaleString()} h` : `${hours} h ${minutes % 60} min`;
}

const playsLabel = (plays: number) => `${plays.toLocaleString()} ${plays === 1 ? "play" : "plays"}`;
const dayLabel = (time: number, long = false) => new Date(time).toLocaleDateString([], long
  ? { weekday: "short", day: "numeric", month: "short", year: "numeric" } : { day: "numeric", month: "short" });

/** A round axis maximum and its half-way line, at least `least`. */
export function axisMaximum(value: number, least = 4): number {
  if (value <= least) return least;
  const step = 10 ** Math.floor(Math.log10(value));
  return [1, 2, 4, 5, 10].map(factor => factor * step).find(candidate => candidate >= value) ?? value;
}

/** Longer ranges are grouped into weeks so every column stays wide enough to point at. */
export function groupDays(days: Day[]): Array<Day & { endMs: number }> {
  const size = days.length > 90 ? 7 : 1;
  const groups: Array<Day & { endMs: number }> = [];
  // Work back from today so that the newest group is always a full one.
  for (let end = days.length; end > 0; end -= size) {
    const part = days.slice(Math.max(0, end - size), end);
    groups.unshift({ startMs: part[0]!.startMs, endMs: part.at(-1)!.startMs,
      plays: part.reduce((sum, day) => sum + day.plays, 0), watchedMs: part.reduce((sum, day) => sum + day.watchedMs, 0) });
  }
  return groups;
}

function ActivityChart({ days, measure }: { days: Day[]; measure: Measure }) {
  const groups = useMemo(() => groupDays(days), [days]);
  const [active, setActive] = useState<number | null>(null);
  const weekly = groups.length !== days.length;
  const amount = (group: Day) => measure === "plays" ? group.plays : group.watchedMs / HOUR_MS;
  const maximum = axisMaximum(Math.max(...groups.map(amount)), measure === "plays" ? 4 : 1);
  const unit = measure === "plays" ? "" : " h";
  const name = (group: Day & { endMs: number }) => group.endMs === group.startMs ? dayLabel(group.startMs, true) : `${dayLabel(group.startMs)} to ${dayLabel(group.endMs)}`;
  const shown = active === null ? null : groups[active] ?? null;
  return <figure className="activity-chart">
    <figcaption>{measure === "plays" ? "Plays" : "Hours watched"} per {weekly ? "week" : "day"}</figcaption>
    <div className="activity-chart__plot" onPointerLeave={() => setActive(null)}>
      <div className="activity-chart__axis" aria-hidden="true">{[maximum, maximum / 2, 0].map(tick => <span key={tick}>{Number(tick.toFixed(1)).toLocaleString()}{tick ? unit : ""}</span>)}</div>
      <div className="activity-chart__bars" role="group" aria-label={`${measure === "plays" ? "Plays" : "Hours watched"} over time`}>
        {groups.map((group, index) => <button type="button" key={group.startMs} aria-label={`${name(group)}: ${playsLabel(group.plays)}, ${watchTimeLabel(group.watchedMs)}`}
          data-active={active === index} onPointerEnter={() => setActive(index)} onFocus={() => setActive(index)} onBlur={() => setActive(null)} onClick={() => setActive(index)}>
          <span style={{ height: `${amount(group) / maximum * 100}%` }} data-empty={amount(group) === 0} /></button>)}
        {shown && <div className="activity-chart__tooltip" style={{ left: `${(active! + .5) / groups.length * 100}%` }} data-side={active! > groups.length / 2 ? "left" : "right"} aria-hidden="true">
          <strong>{name(shown)}</strong><span>{playsLabel(shown.plays)}</span><span>{watchTimeLabel(shown.watchedMs)}</span></div>}
      </div>
      <div className="activity-chart__dates" aria-hidden="true"><span>{dayLabel(groups[0]!.startMs)}</span><span>{weekly ? "This week" : "Today"}</span></div>
    </div>
    <details className="chart-table"><summary>Show as a table</summary><div><table><thead><tr><th scope="col">{weekly ? "Week" : "Day"}</th><th scope="col">Plays</th><th scope="col">Watched</th></tr></thead>
      <tbody>{[...groups].reverse().map(group => <tr key={group.startMs}><th scope="row">{name(group)}</th><td>{group.plays.toLocaleString()}</td><td>{watchTimeLabel(group.watchedMs)}</td></tr>)}</tbody></table></div></details>
  </figure>;
}

function Ranking({ title, entries, measure, name = entry => entry.label, viewers = false, empty }: {
  title: string; entries: Entry[]; measure: Measure; name?: (entry: Entry) => string; viewers?: boolean; empty: string;
}) {
  const ranked = [...entries].sort((left, right) => right[measure] - left[measure]);
  const largest = Math.max(1, ...ranked.map(entry => entry[measure]));
  return <Panel title={title}>{!ranked.length ? <p className="muted-copy">{empty}</p> : <ol className="ranking">{ranked.map(entry => <li key={entry.key}>
    <div><strong>{name(entry)}</strong><span>{measure === "plays" ? playsLabel(entry.plays) : watchTimeLabel(entry.watchedMs)}</span></div>
    <span className="ranking__bar" aria-hidden="true"><span style={{ width: `${entry[measure] / largest * 100}%` }} /></span>
    <small>{measure === "plays" ? `${watchTimeLabel(entry.watchedMs)} watched` : playsLabel(entry.plays)}{viewers ? ` · ${entry.viewers} ${entry.viewers === 1 ? "person" : "people"}` : ""}</small>
  </li>)}</ol>}</Panel>;
}

export function StatisticsPage() {
  const [days, setDays] = useState(30);
  const [measure, setMeasure] = useState<Measure>("plays");
  const [result, refresh] = useQuery<{ playStatistics: PlayStatistics }>({
    query: QUERY, variables: { days, offset: -new Date().getTimezoneOffset() }, requestPolicy: "cache-and-network",
  });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["playback"], refresh);
  const statistics = result.data?.playStatistics;
  const choices = <div className="statistics-filters">
    <div className="spec-filters" role="group" aria-label="Time range">{RANGES.map(([value, label]) =>
      <button type="button" key={value} aria-pressed={days === value} onClick={() => setDays(value)}>{label}</button>)}</div>
    <div className="spec-filters" role="group" aria-label="Measure by">
      <button type="button" aria-pressed={measure === "plays"} onClick={() => setMeasure("plays")}>Plays</button>
      <button type="button" aria-pressed={measure === "watchedMs"} onClick={() => setMeasure("watchedMs")}>Time watched</button></div>
  </div>;
  return <PageSection title="Statistics" description="What gets watched, by whom, and on what.">
    {choices}
    {result.error && <div className="error-card" role="alert">Statistics couldn’t be loaded. <button type="button" className="secondary-button" onClick={() => refresh({ requestPolicy: "network-only" })}>Try again</button></div>}
    {!statistics ? !result.error && <AdminSkeleton label="Loading statistics…" /> : <>
      <div className="statistics-totals">
        <StatTile label="Plays" value={statistics.totalPlays.toLocaleString()} />
        <StatTile label="Time watched" value={watchTimeLabel(statistics.totalWatchedMs)} />
        <StatTile label="People watching" value={statistics.users.length === 10 ? "10+" : statistics.users.length} />
        <StatTile label="Average per day" value={(statistics.totalPlays / days).toLocaleString([], { maximumFractionDigits: 1 })} hint="Plays" />
      </div>
      {statistics.totalPlays === 0 ? <div className="library-empty"><div className="empty-state"><h3>Nothing played in this time</h3><p>Plays show up here as soon as somebody starts watching.</p></div></div> : <>
        <Panel title="Activity"><ActivityChart days={statistics.days} measure={measure} /></Panel>
        <div className="statistics-grid">
          <Ranking title="Most watched" entries={statistics.titles} measure={measure} viewers empty="No titles yet." />
          <Ranking title="People" entries={statistics.users} measure={measure} empty="Nobody yet." />
          <Ranking title="Devices" entries={statistics.platforms} measure={measure} viewers name={entry => platformName(entry.label)} empty="No devices yet." />
          <Ranking title="How it was played" entries={statistics.methods} measure={measure} name={entry => playbackName(entry.label)} empty="Nothing yet." />
        </div>
      </>}
    </>}
  </PageSection>;
}
