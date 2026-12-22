import { t } from "@volt/web-foundation";
import "./loading.css";

/** Geometry matches the content while it loads. Static by design, including
 * reduced-motion and TV clients; no timers, focus targets or image requests. */
export function BrowseSkeleton({ label = t("Loading titles"), hero = false, rows = 2 }: {
  label?: string; hero?: boolean; rows?: number;
}) {
  return <div className="browse-skeleton" role="status" aria-label={label} aria-busy="true">
    <span className="sr-only">{label}</span>
    <div aria-hidden="true">
      {hero && <div className="skeleton-hero"><div className="skeleton-hero-copy">
        <span className="skeleton-block skeleton-heading" /><span className="skeleton-block skeleton-copy" />
        <span className="skeleton-block skeleton-copy" /><span className="skeleton-block skeleton-action" />
      </div></div>}
      {Array.from({ length: rows }, (_, row) => <div className="skeleton-shelf" key={row}>
        <span className="skeleton-block skeleton-heading" />
        <div className="skeleton-cards">{Array.from({ length: 6 }, (_, card) => <div key={card}>
          <div className="skeleton-block skeleton-art" /><span className="skeleton-block skeleton-copy" />
        </div>)}</div>
      </div>)}
    </div>
  </div>;
}
