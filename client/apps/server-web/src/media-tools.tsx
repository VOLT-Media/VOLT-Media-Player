import { msg, t } from "@volt/web-foundation";
import { useQuery } from "urql";

import { useUpdateStatus } from "./updates";

export const MEDIA_TOOLS_QUERY = `query MediaTools { mediaRuntimeStatus { probe { state } streamWorker { state } } }`;

type MediaTools = { mediaRuntimeStatus: { probe: { state: string }; streamWorker: { state: string } } };

const STEPS: Record<string, string> = {
  windows: msg("Download FFmpeg from ffmpeg.org and copy ffmpeg.exe and ffprobe.exe into the resources\\media-tools folder where VOLT Server is installed. Then quit VOLT Server from the system tray and open it again."),
  macos: msg("Open Terminal and run “brew install ffmpeg” (from brew.sh), then check again."),
};

/** Shown only while FFmpeg is missing: libraries stay empty without it, and nothing else says why. */
export function MediaToolsNotice() {
  const [result, check] = useQuery<MediaTools>({ query: MEDIA_TOOLS_QUERY, requestPolicy: "cache-and-network" });
  const status = result.data?.mediaRuntimeStatus;
  const missing = !!status && (status.probe.state !== "READY" || status.streamWorker.state !== "READY");
  const [update] = useUpdateStatus(!missing);
  if (!missing) return null;
  const steps = STEPS[update.data?.serverUpdateStatus.packageKind ?? ""]
    ?? msg("Install the ffmpeg package on the computer VOLT Server runs on, then check again.");
  return <div className="update-notice" role="alert">
    <span>
      <strong>{t("This server needs FFmpeg.")}</strong>{" "}
      {status.probe.state !== "READY"
        ? t("Until it is installed, new films, episodes and music won’t appear in your libraries. Files VOLT has already found are added once it is there.")
        : t("Until it works, videos that a device can’t play as they are won’t start.")}
      <small className="field-help">{t(steps)}</small>
    </span>
    <button className="secondary-button" type="button" disabled={result.fetching} onClick={() => check({ requestPolicy: "network-only" })}>
      {result.fetching ? t("Checking…") : t("Check again")}
    </button>
  </div>;
}
