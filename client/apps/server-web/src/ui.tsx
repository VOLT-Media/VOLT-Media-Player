import { locale, t } from "@volt/web-foundation";
import type { ReactNode } from "react";

import { EmptyCatalogState, FullPageMessage, Panel } from "@volt/web-ui";

export { EmptyCatalogState, FullPageMessage, Panel };

export function PageSection({ title, description, actions, children }: {
  title: string; description: string; actions?: ReactNode; children: ReactNode;
}) {
  return <section className="page-section">
    <header className="page-section__header"><div><h1>{title}</h1><p>{description}</p></div>{actions && <div className="page-actions">{actions}</div>}</header>
    {children}
  </section>;
}

/** Keep page geometry stable without showing a fictional progress percentage. */
export function AdminSkeleton({ label = t("Loading server settings…"), rows = 4 }: { label?: string; rows?: number }) {
  return <div className="admin-skeleton" role="status" aria-label={label}>
    <span className="sr-only">{label}</span>
    <div aria-hidden="true">{Array.from({ length: rows }, (_, index) => <div className="admin-skeleton__row" key={index}>
      <span /><span /><span />
    </div>)}</div>
  </div>;
}

export function StatusChip({
  tone = "neutral",
  children,
}: {
  tone?: "neutral" | "good" | "warn" | "bad" | "accent";
  children: ReactNode;
}) {
  return <span className={`status-chip status-chip--${tone}`}>{children}</span>;
}

export function StatTile({
  label,
  value,
  hint,
}: {
  label: string;
  value: ReactNode;
  hint?: ReactNode;
}) {
  return (
    <article className="stat-tile">
      <span className="stat-tile__label">{label}</span>
      <strong className="stat-tile__value">{value}</strong>
      {hint ? <span className="stat-tile__hint">{hint}</span> : null}
    </article>
  );
}

export function KeyValueList({
  items,
}: {
  items: Array<{ label: string; value: ReactNode }>;
}) {
  return (
    <dl className="key-value-list">
      {items.map((item) => (
        <div key={item.label} className="key-value-list__row">
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function formatTimestamp(value: number | string | null | undefined): string {
  if (value == null || value === "") return t("Not available");
  // GraphQL serializes 64-bit timestamps as decimal strings.
  const date = new Date(Number(value));
  return Number.isFinite(date.getTime()) ? date.toLocaleString(locale()) : t("Not available");
}

export function formatBytes(value: number | null | undefined): string {
  if (value == null) {
    return "—";
  }
  if (value < 1024) {
    return `${value} B`;
  }
  const units = ["KB", "MB", "GB", "TB"];
  let next = value / 1024;
  let unitIndex = 0;
  while (next >= 1024 && unitIndex < units.length - 1) {
    next /= 1024;
    unitIndex += 1;
  }
  return `${next.toFixed(next >= 100 ? 0 : 1)} ${units[unitIndex]}`;
}

export function formatDurationMs(value: number | null | undefined): string {
  if (!value) {
    return "—";
  }
  const totalSeconds = Math.floor(value / 1000);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${hours}h ${minutes}m ${seconds}s`;
  }
  if (minutes > 0) {
    return `${minutes}m ${seconds}s`;
  }
  return `${seconds}s`;
}

export function formatRate(value: number | null | undefined): string {
  if (value == null) {
    return "—";
  }
  return `${value.toFixed(1)}`;
}

export function formatJsonSummary(value: unknown): string {
  if (value == null) {
    return t("No structured summary");
  }
  if (typeof value !== "object") {
    return String(value);
  }
  return JSON.stringify(value, null, 2);
}
