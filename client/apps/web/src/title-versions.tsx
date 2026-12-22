import { useCallback, useEffect, useId, useRef, useState } from "react";
import { formatRuntime } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";
import { startingQuality } from "./player/adaptive-quality";
import { initialQuality } from "./settings-page";
import "./title-versions.css";

export type PlayableVersion = {
  mediaSourceId: string; fileName: string; edition: string | null; fileSizeBytes: number;
  width: number | null; height: number | null; durationMs: number | null; bitrateBps: number | null;
  videoCodec: string | null; mediaFeatures: string[];
  method: "DIRECT_FILE" | "HLS_REMUX" | "HLS_TRANSCODE" | "UNSUPPORTED";
  /** Picked by this person before. */
  isChosen: boolean;
  /** What Play plays now. */
  isSelected: boolean;
};

const CODECS: Record<string, string> = { h264: "H.264", hevc: "HEVC", h265: "HEVC", av1: "AV1", vp9: "VP9", mpeg2video: "MPEG-2" };
/** Shorter differences are only longer credits or logos, not another cut. */
const OTHER_CUT_MS = 60_000;

export function formatFileSize(bytes: number): string {
  const gigabytes = bytes / 1e9;
  if (gigabytes >= 0.95) return `${gigabytes.toFixed(gigabytes < 10 ? 1 : 0)} GB`;
  return `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

/** "Director’s Cut · 4K · HDR". */
export function versionName(version: PlayableVersion): string {
  return [version.edition, ...version.mediaFeatures].filter(Boolean).join(" · ") || version.fileName;
}

export type TitleVersionsState = {
  versions: PlayableVersion[];
  selected: PlayableVersion | undefined;
  saving: boolean;
  failed: boolean;
  /** Remembers a version; null goes back to the best one for the device. */
  choose: (mediaSourceId: string | null) => Promise<void>;
};

/** The files of one film. Empty until they load, and for servers that can't list them. */
export function useTitleVersions(runtime: VoltRuntimeLike, playableRef: string | null | undefined, revision: number): TitleVersionsState {
  const [loaded, setLoaded] = useState<{ playableRef: string; versions: PlayableVersion[] } | null>(null);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const request = useRef(0);
  const load = useCallback(async () => {
    if (!playableRef || !runtime.loadPlayableVersions) return;
    const current = ++request.current;
    const quality = startingQuality(runtime, initialQuality(runtime.authSnapshot().viewer?.profile.id));
    const result = await runtime.loadPlayableVersions(playableRef, quality);
    if (request.current === current) setLoaded({ playableRef, versions: result.playableVersions ?? [] });
  }, [runtime, playableRef]);
  useEffect(() => {
    setFailed(false);
    void load().catch(() => { /* Play still works, and picks the version itself. */ });
    return () => { request.current++; };
  }, [load, revision]);

  const choose = async (mediaSourceId: string | null) => {
    if (saving || !playableRef || !runtime.setPlayableVersion) return;
    setSaving(true); setFailed(false);
    try {
      await runtime.setPlayableVersion(playableRef, mediaSourceId);
      await load();
    } catch { setFailed(true); }
    finally { setSaving(false); }
  };
  const versions = loaded && loaded.playableRef === playableRef ? loaded.versions : [];
  return { versions, selected: versions.find(version => version.isSelected), saving, failed, choose };
}

/** Lets someone pick a file when a film has more than one. */
export function TitleVersions({ versions, selected, saving, failed, choose, title }: TitleVersionsState & { title: string }) {
  const heading = useId();
  if (versions.length < 2) return null;
  const durations = versions.flatMap(version => version.durationMs ?? []);
  const cutsDiffer = Math.max(...durations) - Math.min(...durations) > OTHER_CUT_MS;
  const names = versions.map(versionName);
  const automatic = !versions.some(version => version.isChosen);
  return <section className="title-versions" aria-labelledby={heading}>
    <h3 id={heading}>Versions</h3>
    <div className="version-list" role="group" aria-label={`Version of ${title} to play`} aria-busy={saving}>
      <button type="button" className="version-option" aria-pressed={automatic} data-browse-item="version:automatic" onClick={() => void choose(null)}>
        <strong>Automatic</strong>
        <small>Best for this device{automatic && selected ? `: ${versionName(selected)}` : ""}</small>
      </button>
      {versions.map((version, index) => {
        const unsupported = version.method === "UNSUPPORTED";
        const facts = [
          formatFileSize(version.fileSizeBytes),
          version.videoCodec ? CODECS[version.videoCodec.toLowerCase()] ?? version.videoCodec.toUpperCase() : null,
          cutsDiffer && version.durationMs ? formatRuntime(version.durationMs) : null,
          unsupported ? "Can’t play on this device" : version.method === "HLS_TRANSCODE" ? "Converted for this device" : null,
        ].filter(Boolean).join(" · ");
        // Two files can look the same from their picture alone.
        const alike = names.indexOf(names[index]) !== names.lastIndexOf(names[index]);
        return <button type="button" className="version-option" key={version.mediaSourceId} disabled={unsupported}
          aria-pressed={version.isChosen} title={version.fileName} data-browse-item={`version:${version.mediaSourceId}`}
          onClick={() => void choose(version.mediaSourceId)}>
          <strong>{names[index]}</strong><small>{facts}</small>
          {alike ? <small className="version-file">{version.fileName}</small> : null}
        </button>;
      })}
    </div>
    {failed ? <p className="title-action-error" role="alert">Your choice couldn’t be saved. Try again.</p> : null}
  </section>;
}
