import { rich } from "@volt/web-ui";
import { locale, t } from "@volt/web-foundation";
import { useEffect, useId, useRef, useState } from "react";
import { chartSegments } from "./chart-series";

export type ResourcePoint = { occurredAtMs: number; value: number; voltValue?: number | null };
export function ResourceGraph({ title, value, voltValue = t("Unavailable"), detail, points }: {
  title: string; value: string; voltValue?: string; detail: string; points: ResourcePoint[];
}) {
  const id = useId().replaceAll(":", "");
  const chart = useRef<SVGSVGElement>(null);
  const [width, setWidth] = useState(600);
  const samples = points.filter(point => Number.isFinite(point.value) && Number.isFinite(Number(point.occurredAtMs)));
  const hasSamples = samples.length > 0;
  useEffect(() => {
    if (!chart.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(Math.max(240, Math.round(entry.contentRect.width))); });
    observer.observe(chart.current);
    return () => observer.disconnect();
  }, [hasSamples]);
  const start = Number(samples[0]?.occurredAtMs ?? 0);
  const span = Math.max(60_000, Number(samples.at(-1)?.occurredAtMs ?? 0) - start);
  const right = width - 12;
  const x = (point: ResourcePoint) => 32 + (Number(point.occurredAtMs) - start) / span * (right - 32);
  const y = (percent: number) => 142 - Math.min(100, Math.max(0, percent)) / 100 * 114;
  const series = [{ key: "system", color: "#1FAAA6", sample: (point: ResourcePoint) => point.value },
    { key: "volt", color: "#D0821F", sample: (point: ResourcePoint) => point.voltValue }];
  return <article className="resource-graph"><header><div><h3>{title}</h3><p>{detail}</p></div></header>
    <div className="chart-legend resource-legend"><span className="legend-system">{rich("System {rate}", { rate: <strong>{value}</strong> })}</span><span className="legend-volt">Volt <strong>{voltValue}</strong></span></div>
    {!hasSamples ? <p className="chart-empty">{t("Collecting server activity…")}</p> : <svg ref={chart} viewBox={`0 0 ${width} 180`} role="img" aria-label={t("{title} over the selected time range: system and Volt usage; 0 to 100 percent of the whole machine", { title })}>
      <defs>{series.map(s => <linearGradient key={s.key} id={`${id}-${s.key}`} x1="0" y1="0" x2="0" y2="1"><stop stopColor={s.color} stopOpacity=".2" /><stop offset="1" stopColor={s.color} stopOpacity="0" /></linearGradient>)}</defs>
      {[0, 50, 100].map(n => <g key={n}><line x1="32" x2={right} y1={142 - n * 1.14} y2={142 - n * 1.14} className="chart-grid" /><text x="23" y={146 - n * 1.14} textAnchor="end">{n}</text></g>)}
      {series.map(s => <g key={s.key}>{chartSegments(samples, s.sample, x, y).map((line, index) => <g key={index}>
        <polygon points={`${line.split(" ")[0].split(",")[0]},142 ${line} ${line.split(" ").at(-1)!.split(",")[0]},142`} fill={`url(#${id}-${s.key})`} />
        <polyline points={line} className={`chart-line chart-line--${s.key}`} />
      </g>)}{samples.map(point => { const v = s.sample(point); return v == null || !Number.isFinite(v) ? null : <circle key={point.occurredAtMs} cx={x(point)} cy={y(v)} r={samples.length === 1 ? 3 : 2} fill={s.color}><title>{s.key === "system" ? t("System") : "Volt"} · {new Date(Number(point.occurredAtMs)).toLocaleTimeString(locale())} · {v.toFixed(1)}%</title></circle>; })}</g>)}
      <text x="32" y="169">{new Date(start).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}</text><text x={right} y="169" textAnchor="end">{new Date(Number(samples.at(-1)!.occurredAtMs)).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}</text>
    </svg>}
  </article>;
}


