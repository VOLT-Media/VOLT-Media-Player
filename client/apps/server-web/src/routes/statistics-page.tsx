import { locale, plural, t } from "@volt/web-foundation";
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

const ENTRY = "{ key label plays watchedMs viewers }";
const QUERY = `query PlayStatistics($days: Int!, $offset: Int!) {
  playStatistics: playReport(days: $days, utcOffsetMinutes: $offset) {
    totalPlays totalWatchedMs days { startMs plays watchedMs }
    titles ${ENTRY} users ${ENTRY} platforms ${ENTRY} methods ${ENTRY}
  }
}`;
const RANGES = [7, 30, 90, 365];
const HOUR_MS = 3_600_000;

export function watchTimeLabel(milliseconds: number): string {
  const minutes = Math.round(milliseconds / 60_000);
  if (minutes < 60) return t("{minutes} min", { minutes });
  const hours = Math.floor(minutes / 60);
  return hours >= 100 || minutes % 60 === 0 ? t("{hours} h", { hours: hours.toLocaleString(locale()) }) : t("{hours} h {minutes} min", { hours, minutes: minutes % 60 });
}

const playsLabel = (plays: number) => plural(plays, "{count} play", "{count} plays");
const dayLabel = (time: number, long = false) => new Date(time).toLocaleDateString(locale(), long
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
  const name = (group: Day & { endMs: number }) => group.endMs === group.startMs ? dayLabel(group.startMs, true) : t("{first} to {last}", { first: dayLabel(group.startMs), last: dayLabel(group.endMs) });
  const shown = active === null ? null : groups[active] ?? null;
  return <figure className="activity-chart">
    <figcaption>{measure === "plays" ? weekly ? t("Plays per week") : t("Plays per day") : weekly ? t("Hours watched per week") : t("Hours watched per day")}</figcaption>
    <div className="activity-chart__plot" onPointerLeave={() => setActive(null)}>
      <div className="activity-chart__axis" aria-hidden="true">{[maximum, maximum / 2, 0].map(tick => <span key={tick}>{Number(tick.toFixed(1)).toLocaleString(locale())}{tick ? unit : ""}</span>)}</div>
      <div className="activity-chart__bars" role="group" aria-label={measure === "plays" ? t("Plays over time") : t("Hours watched over time")}>
        {groups.map((group, index) => <button type="button" key={group.startMs} aria-label={`${name(group)}: ${playsLabel(group.plays)}, ${watchTimeLabel(group.watchedMs)}`}
          data-active={active === index} onPointerEnter={() => setActive(index)} onFocus={() => setActive(index)} onBlur={() => setActive(null)} onClick={() => setActive(index)}>
          <span style={{ height: `${amount(group) / maximum * 100}%` }} data-empty={amount(group) === 0} /></button>)}
        {shown && <div className="activity-chart__tooltip" style={{ left: `${(active! + .5) / groups.length * 100}%` }} data-side={active! > groups.length / 2 ? "left" : "right"} aria-hidden="true">
          <strong>{name(shown)}</strong><span>{playsLabel(shown.plays)}</span><span>{watchTimeLabel(shown.watchedMs)}</span></div>}
      </div>
      <div className="activity-chart__dates" aria-hidden="true"><span>{dayLabel(groups[0]!.startMs)}</span><span>{weekly ? t("This week") : t("Today")}</span></div>
    </div>
    <details className="chart-table"><summary>{t("Show as a table")}</summary><div><table><thead><tr><th scope="col">{weekly ? t("Week") : t("Day")}</th><th scope="col">{t("Plays")}</th><th scope="col">{t("Watched")}</th></tr></thead>
      <tbody>{[...groups].reverse().map(group => <tr key={group.startMs}><th scope="row">{name(group)}</th><td>{group.plays.toLocaleString(locale())}</td><td>{watchTimeLabel(group.watchedMs)}</td></tr>)}</tbody></table></div></details>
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
    <small>{measure === "plays" ? t("{watchTime} watched", { watchTime: watchTimeLabel(entry.watchedMs) }) : playsLabel(entry.plays)}{viewers ? ` · ${plural(entry.viewers, "{count} person", "{count} people")}` : ""}</small>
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
    <div className="spec-filters" role="group" aria-label={t("Time range")}>{RANGES.map(value =>
      <button type="button" key={value} aria-pressed={days === value} onClick={() => setDays(value)}>{value === 365 ? t("12 months") : t("{count} days", { count: value })}</button>)}</div>
    <div className="spec-filters" role="group" aria-label={t("Measure by")}>
      <button type="button" aria-pressed={measure === "plays"} onClick={() => setMeasure("plays")}>{t("Plays")}</button>
      <button type="button" aria-pressed={measure === "watchedMs"} onClick={() => setMeasure("watchedMs")}>{t("Time watched")}</button></div>
  </div>;
  return <PageSection title={t("Statistics")} description={t("What gets watched, by whom, and on what.")}>
    {choices}
    {result.error && <div className="error-card" role="alert">{t("Statistics couldn’t be loaded.")} <button type="button" className="secondary-button" onClick={() => refresh({ requestPolicy: "network-only" })}>{t("Try again")}</button></div>}
    {!statistics ? !result.error && <AdminSkeleton label={t("Loading statistics…")} /> : <>
      <div className="statistics-totals">
        <StatTile label={t("Plays")} value={statistics.totalPlays.toLocaleString(locale())} />
        <StatTile label={t("Time watched")} value={watchTimeLabel(statistics.totalWatchedMs)} />
        <StatTile label={t("People watching")} value={statistics.users.length === 10 ? "10+" : statistics.users.length} />
        <StatTile label={t("Average per day")} value={(statistics.totalPlays / days).toLocaleString(locale(), { maximumFractionDigits: 1 })} hint={t("Plays")} />
      </div>
      {statistics.totalPlays === 0 ? <div className="empty-note"><h3>{t("Nothing played in this time")}</h3><p>{t("Plays show up here as soon as somebody starts watching.")}</p></div> : <>
        <Panel title={t("Activity")}><ActivityChart days={statistics.days} measure={measure} /></Panel>
        <div className="statistics-grid">
          <Ranking title={t("Most watched")} entries={statistics.titles} measure={measure} viewers empty={t("No titles yet.")} />
          <Ranking title={t("People")} entries={statistics.users} measure={measure} empty={t("Nobody yet.")} />
          <Ranking title={t("Devices")} entries={statistics.platforms} measure={measure} viewers name={entry => platformName(entry.label)} empty={t("No devices yet.")} />
          <Ranking title={t("How it was played")} entries={statistics.methods} measure={measure} name={entry => playbackName(entry.label)} empty={t("Nothing yet.")} />
        </div>
      </>}
    </>}
  </PageSection>;
}
