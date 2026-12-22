import { t, plural, msg } from "@volt/web-foundation";
import { useEffect, useId, useRef, useState } from "react";
import { isTelevisionBackKey } from "./device";
import type { VoltRuntimeLike } from "./runtime/module";
import "./title-actions.css";

function CheckMark() {
  return <svg className="watched-check" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m5 12.5 4.5 4.5L19 7.5" /></svg>;
}

/** The reference the server keeps an episode's watched state and rating under. */
export const episodeItemRef = (episode: { episodeId: string; userData?: { itemRef: string } | null }) =>
  episode.userData?.itemRef ?? `episode:${episode.episodeId}`;

/** A tick on artwork that has been watched, where there is no button for it. */
export function WatchedMark() {
  return <span className="watched-mark"><CheckMark /><span className="sr-only">{t("Watched")}</span></span>;
}

/** Marks a movie, a whole show, a season or one episode as watched, and undoes it. */
export function WatchedButton({ runtime, itemRefs, played, subject, whole, compact = false, onChange }: {
  runtime: VoltRuntimeLike;
  /** One title or episode, or every episode of a season. */
  itemRefs: string[];
  played: boolean;
  /** Read after the action, such as "season 2" or an episode name. */
  subject: string;
  /** Named on the button when it marks a group. */
  whole?: "season";
  /** A round tick beside an episode instead of a labelled button. */
  compact?: boolean;
  onChange?: (played: boolean) => void;
}) {
  // The new state shows at once and gives way to the page's own data when that arrives.
  const [pending, setPending] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => { setPending(null); }, [played]);
  const watched = pending ?? played;
  async function toggle() {
    if (saving || !itemRefs.length) return;
    const next = !watched;
    setPending(next); setSaving(true); setFailed(false);
    try {
      if (itemRefs.length === 1) await runtime.setUserItemPlayed(itemRefs[0], next, null);
      else await runtime.setUserItemsPlayed(itemRefs, next);
      onChange?.(next);
    } catch {
      if (mounted.current) { setPending(null); setFailed(true); }
    } finally { if (mounted.current) setSaving(false); }
  }
  const action = watched ? t("Mark as unwatched") : t("Mark as watched");
  return <>
    <button type="button" className={compact ? "watched-toggle" : "secondary-button watched-button"} aria-pressed={watched} aria-busy={saving}
      aria-label={compact ? `${action}: ${subject}` : undefined} title={failed ? t("That couldn’t be saved. Try again.") : action}
      data-browse-item={compact ? `watched:${itemRefs[0]}` : undefined} onClick={() => void toggle()}>
      <CheckMark />{compact ? null : watched ? whole ? t("Season watched") : t("Watched") : whole ? t("Mark season watched") : t("Mark watched")}
    </button>
    {failed ? <span className={compact ? "sr-only" : "title-action-error"} role="alert">{t("Couldn’t save {subject}. Try again.", { subject })}</span> : null}
  </>;
}

const STARS = [1, 2, 3, 4, 5];
const STAR_NAMES = [msg("Awful"), msg("Poor##rating"), msg("OK##rating"), msg("Good##rating"), msg("Great")];
/** The server keeps ratings out of 10, like Jellyfin and Plex; people choose one to five stars. */
const starsFrom = (rating: number | null | undefined) => rating == null ? 0 : Math.max(0, Math.min(5, Math.round(rating / 2)));

function Star({ filled }: { filled: boolean }) {
  return <svg viewBox="0 0 24 24" fill={filled ? "currentColor" : "none"} stroke="currentColor" strokeWidth="1.7" strokeLinejoin="round" aria-hidden="true"><path d="m12 2.8 2.9 5.9 6.5.9-4.7 4.6 1.1 6.4-5.8-3-5.8 3 1.1-6.4L2.6 9.6l6.5-.9Z" /></svg>;
}

/** One button in the title's action row that opens into five stars, so a remote passes it in one press. */
export function RatingButton({ runtime, itemRef, rating, title }: {
  runtime: VoltRuntimeLike; itemRef: string; rating: number | null | undefined; title: string;
}) {
  const [stored, setStored] = useState<number | null>(rating ?? null);
  const [open, setOpen] = useState(false);
  const [hover, setHover] = useState(0);
  const [alignEnd, setAlignEnd] = useState(false);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLSpanElement>(null);
  const panelId = useId();
  const stars = starsFrom(stored);
  useEffect(() => { setStored(rating ?? null); }, [rating, itemRef]);
  useEffect(() => {
    if (!open) { setHover(0); setAlignEnd(false); return; }
    if (panel.current && panel.current.getBoundingClientRect().right > document.documentElement.clientWidth - 8) setAlignEnd(true);
    panel.current?.querySelectorAll<HTMLElement>("button")[Math.max(0, stars - 1)]?.focus({ preventScroll: true });
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !panel.current?.contains(event.target) && !button.current?.contains(event.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  // Opening decides where focus starts; choosing a star must not move it again.
  }, [open]);
  function close() { setOpen(false); button.current?.focus({ preventScroll: true }); }
  async function rate(value: number | null) {
    if (saving) return;
    const before = stored;
    setStored(value); setSaving(true); setFailed(false);
    close();
    try { await runtime.setUserItemRating(itemRef, value); }
    catch { setStored(before); setFailed(true); }
    finally { setSaving(false); }
  }
  return <span className="rating-control" onBlur={event => {
    if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) setOpen(false);
  }} onKeyDown={event => {
    if (!open || !isTelevisionBackKey(event)) return;
    event.preventDefault(); event.stopPropagation();
    close();
  }}>
    <button ref={button} type="button" className="secondary-button rating-button" aria-expanded={open} aria-controls={open ? panelId : undefined}
      aria-label={stars ? t("Your rating: {stars} of 5 stars. Change", { stars }) : t("Rate {title}", { title })} onClick={() => setOpen(value => !value)}>
      <Star filled={stars > 0} />{stars ? `${stars}/5` : t("Rate")}
    </button>
    {open ? <span ref={panel} id={panelId} className={`rating-panel${alignEnd ? " rating-panel-end" : ""}`} role="group" aria-label={t("Rate {title}", { title })} onPointerLeave={() => setHover(0)}>
      {STARS.map(value => <button key={value} type="button" className="rating-star" aria-pressed={stars === value}
        aria-label={`${plural(value, "{count} star", "{count} stars")}, ${t(STAR_NAMES[value - 1])}`}
        onPointerEnter={() => setHover(value)} onFocus={event => { if (event.currentTarget.matches(":focus-visible")) setHover(value); }} onClick={() => void rate(value * 2)}>
        <Star filled={value <= (hover || stars)} />
      </button>)}
      {stars ? <button type="button" className="rating-clear" onFocus={() => setHover(0)} onClick={() => void rate(null)}>{t("Clear")}</button> : null}
    </span> : null}
    {failed ? <span className="title-action-error" role="alert">{t("Couldn’t save your rating. Try again.")}</span> : null}
  </span>;
}
