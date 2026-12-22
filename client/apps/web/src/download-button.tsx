import { msg, t } from "@volt/web-foundation";
import { useEffect, useId, useState } from "react";
import { isTelevision } from "./device";
import {
  downloadsBridge, loadDownloadOptions, rememberedQuality, rememberQuality, removeDownloads, startDownloads, summarize,
  useDownloads, type DownloadOptions, type DownloadQuality,
} from "./downloads";
import type { VoltRuntimeLike } from "./runtime/module";
import { SavedDialog } from "./saved-lists";
import "./downloads.css";

const QUALITIES: Record<DownloadQuality, [name: string, detail: string]> = {
  ORIGINAL: [msg("Original##quality"), msg("The best this device can play")],
  HIGH: [msg("High##quality"), msg("Up to 1080p")],
  MEDIUM: [msg("Medium##quality"), msg("Up to 720p")],
  LOW: [msg("Low##quality"), msg("Up to 480p")],
};

export function formatBytes(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  return `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

function DownloadIcon({ done, percent }: { done: boolean; percent: number | null }) {
  if (done) return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M5 20h14M7 10.5l4 4 7-9" /></svg>;
  if (percent !== null) return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" aria-hidden="true">
    <circle cx="12" cy="12" r="9" opacity=".3" /><circle cx="12" cy="12" r="9" pathLength="100" strokeDasharray={`${Math.max(3, percent)} 100`} strokeLinecap="round" transform="rotate(-90 12 12)" />
  </svg>;
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M5 20h14" /></svg>;
}

/** Keeps a movie, an episode or a season on this phone. Only the phone apps can, so it shows nowhere else. */
export function DownloadButton({ runtime, itemRefs, subject, whole, posterUrl, compact = false }: {
  runtime: VoltRuntimeLike;
  /** One title or episode, or every episode of a season. */
  itemRefs: string[];
  /** What is downloaded, such as "Season 2" or an episode's name. */
  subject: string;
  /** Named on the button when it downloads a group. */
  whole?: "season";
  posterUrl?: string | null;
  compact?: boolean;
}) {
  const { items, freeBytes } = useDownloads();
  const [open, setOpen] = useState(false);
  if (!downloadsBridge() || isTelevision(navigator.userAgent) || !itemRefs.length ||
    !runtime.authSnapshot().viewer?.policy.download_allowed) return null;
  const summary = summarize(items, itemRefs);
  const active = summary.state === "active";
  const label = summary.state === "done" ? t("Downloaded") : summary.state === "failed" ? t("Download failed")
    : active ? summary.percent === null ? t("Waiting to download") : t("Downloading {percent}%", { percent: summary.percent })
    : whole ? t("Download season") : t("Download");
  return <>
    <button type="button" className={compact ? "watched-toggle download-toggle" : "secondary-button download-button"} data-state={summary.state}
      aria-haspopup="dialog" aria-label={compact ? `${label}: ${subject}` : undefined} title={compact ? label : undefined} onClick={() => setOpen(true)}>
      <DownloadIcon done={summary.state === "done"} percent={active ? summary.percent ?? 0 : null} />{compact ? null : label}
    </button>
    {open ? summary.state === "none"
      ? <QualityDialog runtime={runtime} itemRefs={summary.missing} subject={subject} posterUrl={posterUrl} freeBytes={freeBytes ?? null} onClose={() => setOpen(false)} />
      : <ManageDialog runtime={runtime} itemRefs={itemRefs} subject={subject} posterUrl={posterUrl} onClose={() => setOpen(false)} /> : null}
  </>;
}

function QualityDialog({ runtime, itemRefs, subject, posterUrl, freeBytes, onClose }: {
  runtime: VoltRuntimeLike; itemRefs: string[]; subject: string; posterUrl?: string | null; freeBytes: number | null; onClose: () => void;
}) {
  // What was missing when the dialog opened: starting the download must not change the question.
  const [refs] = useState(itemRefs);
  const [options, setOptions] = useState<DownloadOptions | null>(null);
  const [quality, setQuality] = useState<DownloadQuality>(rememberedQuality);
  const [problem, setProblem] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const group = useId();
  useEffect(() => {
    let current = true;
    setProblem(null);
    loadDownloadOptions(runtime, refs).then(found => { if (current) setOptions(found); })
      .catch(() => { if (current) setProblem(t("The server couldn’t be asked about this download.")); });
    return () => { current = false; };
  }, [runtime, refs, attempt]);
  const chosen = options?.options.find(option => option.quality === quality) ?? options?.options[0];
  const tooLarge = chosen && freeBytes !== null && chosen.estimatedBytes > freeBytes;

  async function start() {
    if (!chosen || starting) return;
    setStarting(true); setProblem(null);
    rememberQuality(quality);
    try {
      const left = await startDownloads(runtime, refs, chosen.quality, posterUrl);
      if (left) { setProblem(left); setOptions({ options: [], available: 0, message: null }); }
      else onClose();
    } catch (reason) { setProblem(reason instanceof Error ? reason.message : t("The download couldn’t start.")); }
    finally { setStarting(false); }
  }

  return <SavedDialog label={t("Download {subject}", { subject })} onClose={onClose}>
    <h2>{t("Download")}</h2><p className="saved-dialog-title">{subject}</p>
    {options?.options.length ? <>
      <div className="saved-choices" role="radiogroup" aria-label={t("Quality")}>
        {options.options.map(option => <label className="saved-choice download-choice" key={option.quality}>
          <input type="radio" name={group} checked={option === chosen} onChange={() => setQuality(option.quality)} />
          <span><strong>{t(QUALITIES[option.quality][0])}</strong><small>{t(QUALITIES[option.quality][1])}</small></span>
          <small>{option.needsPreparing ? t("about {size}", { size: formatBytes(option.estimatedBytes) }) : formatBytes(option.estimatedBytes)}</small>
        </label>)}
      </div>
      {options.message ? <p>{t("{available} of {total} can be downloaded.", { available: options.available, total: refs.length })} {options.message}</p> : null}
      {chosen?.needsPreparing ? <p className="download-note">{t("The server prepares this first, which can take a while. You can close the app while it does.")}</p> : null}
      {tooLarge ? <p role="alert" className="saved-error">{t("This device only has {size} free.", { size: formatBytes(freeBytes) })}</p> : null}
    </> : options && !problem ? <p role="alert">{options.message ?? t("This can’t be downloaded right now.")}</p>
      : !options && !problem ? <p role="status">{t("Checking sizes…")}</p> : null}
    {problem ? <p role="alert" className="saved-error">{problem}</p> : null}
    <div className="saved-dialog-actions">
      {options?.options.length ? <button type="button" className="primary-button" data-autofocus aria-busy={starting} disabled={!!tooLarge} onClick={() => void start()}>{t("Download")}</button>
        : problem && !options ? <button type="button" className="primary-button" onClick={() => setAttempt(value => value + 1)}>{t("Try again")}</button> : null}
      <button type="button" className="secondary-button" onClick={onClose}>{options?.options.length ? t("Cancel") : t("Close")}</button>
    </div>
  </SavedDialog>;
}

function ManageDialog({ runtime, itemRefs, subject, posterUrl, onClose }: {
  runtime: VoltRuntimeLike; itemRefs: string[]; subject: string; posterUrl?: string | null; onClose: () => void;
}) {
  const { items } = useDownloads();
  const summary = summarize(items, itemRefs);
  const [problem, setProblem] = useState<string | null>(null);
  const failed = items.filter(item => itemRefs.includes(item.itemRef) && item.state === "failed");
  const several = itemRefs.length > 1;
  async function retry() {
    setProblem(null);
    try {
      for (const quality of new Set(failed.map(item => item.quality)))
        await startDownloads(runtime, failed.filter(item => item.quality === quality).map(item => item.itemRef), quality, posterUrl);
    } catch (reason) { setProblem(reason instanceof Error ? reason.message : t("The download couldn’t start.")); }
  }
  return <SavedDialog label={t("Download of {subject}", { subject })} onClose={onClose}>
    <h2>{summary.state === "done" ? t("Downloaded") : summary.state === "failed" ? t("Download failed") : summary.state === "none" ? t("Not downloaded") : t("Downloading")}</h2>
    <p className="saved-dialog-title">{subject}</p>
    {summary.state === "done" ? <p>{several ? t("These are on your device. Open Downloads to watch without the server.") : t("This is on your device. Open Downloads to watch without the server.")}</p>
      : summary.state === "active" ? <p role="status">{summary.percent === null ? t("It starts as soon as the server is ready. You can leave this page.") : t("{percent}% done. You can leave this page.", { percent: summary.percent })}</p>
      : summary.state === "failed" ? <p role="alert">{summary.message ?? t("Something went wrong.")}</p> : null}
    {problem ? <p role="alert" className="saved-error">{problem}</p> : null}
    <div className="saved-dialog-actions">
      {summary.state === "failed" ? <button type="button" className="primary-button" data-autofocus onClick={() => void retry()}>{t("Try again")}</button>
        : <button type="button" className="primary-button" data-autofocus onClick={() => { onClose(); downloadsBridge()?.open(); }}>{t("Open Downloads")}</button>}
      <button type="button" className="secondary-button saved-danger" onClick={() => { removeDownloads(itemRefs); onClose(); }}>{summary.state === "active" ? t("Cancel download") : several ? t("Delete downloads") : t("Delete download")}</button>
      <button type="button" className="secondary-button" onClick={onClose}>{t("Close")}</button>
    </div>
  </SavedDialog>;
}
