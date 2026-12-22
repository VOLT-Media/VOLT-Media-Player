import { rich } from "@volt/web-ui";
import { msg, plural, t } from "@volt/web-foundation";
import { AdminSkeleton } from "../ui";
import { useEffect, useState } from "react";
import { useQuery } from "urql";

import type { AuthSnapshot } from "@volt/web-foundation";

import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import {
  expectGraphqlResult,
  graphqlErrorMessage,
} from "../graphql";
import {
  useHandleGraphqlError,
  useSessionClient,
} from "../session";
import { canManageOperations } from "../permissions";
import {
  EmptyCatalogState,
  KeyValueList,
  PageSection,
  Panel,
  StatusChip,
  formatTimestamp,
} from "../ui";

const HARDWARE_ACCELERATION_QUERY = `
  query LoadHardwareAccelerationStatus {
    hardwareAccelerationStatus {
      state
      policyMode
      encodingProfile
      forcedStackKind
      hostFingerprint
      ffmpegBinaryPath
      ffmpegVersion
      fixtureBundleVersion
      fixtureBundleDigest
      lastCompletedValidationAtMs
      validationInProgress
      recommendation {
        selectionReason
        summary
        executionPath {
          mode
          stackKind
          deviceName
          devicePath
        }
      }
      hostDevices {
        id
        displayName
        renderNode
        driver
        stacks
      }
      stacks {
        stackKind
        validationState
        applicable
        deviceName
        devicePath
        supportsFullHardware
        supportsEncodeOnlyHybrid
        supportsH264Encode
        supportsResize
        activeWorkers
        softLimit
        atCapacity
        quarantineUntilMs
        lastValidatedAtMs
        recentStartupFailures
        lastErrorSummary
        decodeProfiles {
          profileKey
          validationState
          fullHardwareSupported
          lastValidatedAtMs
          lastErrorSummary
        }
      }
    }
  }
`;

const SET_POLICY_MUTATION = `
  mutation SetHardwareAccelerationPolicy($input: SetHardwareAccelerationPolicyInputType!) {
    setHardwareAccelerationPolicy(input: $input) {
      forcedStackKind
      policyMode
      encodingProfile
    }
  }
`;

const REVALIDATE_MUTATION = `
  mutation RevalidateHardwareAcceleration {
    revalidateHardwareAcceleration {
      validationInProgress
    }
  }
`;

type HardwareAccelerationQueryData = {
  hardwareAccelerationStatus: {
    state: string;
    policyMode: "AUTOMATIC" | "SOFTWARE_ONLY" | "FORCE_STACK";
    encodingProfile: "NORMAL" | "PERFORMANCE" | "QUALITY";
    forcedStackKind: string | null;
    hostFingerprint: string;
    ffmpegBinaryPath: string | null;
    ffmpegVersion: string | null;
    fixtureBundleVersion: string | null;
    fixtureBundleDigest: string | null;
    lastCompletedValidationAtMs: number | null;
    validationInProgress: boolean;
    recommendation: {
      selectionReason: string;
      summary: string;
      executionPath: {
        mode: string;
        stackKind: string | null;
        deviceName: string | null;
        devicePath: string | null;
      };
    };
    hostDevices: Array<{
      id: string;
      displayName: string;
      renderNode: string | null;
      driver: string | null;
      stacks: string[];
    }>;
    stacks: Array<{
      stackKind: string;
      validationState: string;
      applicable: boolean;
      deviceName: string | null;
      devicePath: string | null;
      supportsFullHardware: boolean;
      supportsEncodeOnlyHybrid: boolean;
      supportsH264Encode: boolean;
      supportsResize: boolean;
      activeWorkers: number;
      softLimit: number | null;
      atCapacity: boolean;
      quarantineUntilMs: number | null;
      lastValidatedAtMs: number | null;
      recentStartupFailures: number;
      lastErrorSummary: string | null;
      decodeProfiles: Array<{
        profileKey: string;
        validationState: string;
        fullHardwareSupported: boolean;
        lastValidatedAtMs: number | null;
        lastErrorSummary: string | null;
      }>;
    }>;
  };
};

type EncodingProfile = "NORMAL" | "PERFORMANCE" | "QUALITY";
type PolicyMode = "AUTOMATIC" | "SOFTWARE_ONLY" | "FORCE_STACK";
const profiles: Array<{ value: EncodingProfile; title: string; description: string }> = [
  { value: "NORMAL", title: msg("Normal"), description: msg("A balance of picture quality and server load.") },
  { value: "PERFORMANCE", title: msg("Performance"), description: msg("Prioritise speed and more simultaneous streams.") },
  { value: "QUALITY", title: msg("Quality"), description: msg("Spend more processing time on picture quality.") },
];

export function HardwareAccelerationPage({ auth }: { auth: AuthSnapshot }) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const canManage = canManageOperations(auth);
  const [localError, setLocalError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState<"save" | "check" | null>(null);
  const [policyModeDraft, setPolicyModeDraft] = useState<PolicyMode>("AUTOMATIC");
  const [forcedStackDraft, setForcedStackDraft] = useState("");
  const [profileDraft, setProfileDraft] = useState<EncodingProfile>("NORMAL");
  const [result, reexecute] = useQuery<HardwareAccelerationQueryData>({ query: HARDWARE_ACCELERATION_QUERY, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["operations"], reexecute);
  const status = result.data?.hardwareAccelerationStatus;
  // Live hardware updates must not discard edits to the form.
  useEffect(() => {
    if (status) {
      setPolicyModeDraft(status.policyMode);
      setForcedStackDraft(status.forcedStackKind ?? "");
      setProfileDraft(status.encodingProfile ?? "NORMAL");
    }
  }, [status?.policyMode, status?.forcedStackKind, status?.encodingProfile]);
  useEffect(() => {
    if (!status?.validationInProgress) return;
    const timer = window.setInterval(() => reexecute({ requestPolicy: "network-only" }), 2000);
    return () => clearInterval(timer);
  }, [status?.validationInProgress, reexecute]);
  const reset = () => {
    if (!status) return;
    setPolicyModeDraft(status.policyMode);
    setForcedStackDraft(status.forcedStackKind ?? "");
    setProfileDraft(status.encodingProfile ?? "NORMAL");
    setSaved(false); setLocalError(null);
  };
  const runAction = async (action: "save" | "check") => {
    if (!canManage || busy) return;
    setBusy(action); setLocalError(null); setSaved(false);
    try {
      if (action === "save") {
        await expectGraphqlResult(client.mutation(SET_POLICY_MUTATION, { input: {
          policyMode: policyModeDraft,
          forcedStackKind: policyModeDraft === "FORCE_STACK" ? forcedStackDraft : null,
          encodingProfile: profileDraft,
        } }).toPromise());
        setSaved(true);
      } else {
        await expectGraphqlResult(client.mutation(REVALIDATE_MUTATION, {}).toPromise());
      }
      invalidate(["operations", "audit"]);
      reexecute({ requestPolicy: "network-only" });
    } catch (error) {
      setLocalError(graphqlErrorMessage(error as Error));
    } finally { setBusy(null); }
  };
  const description = t("Choose how your server prepares video for your devices.");
  if (!status) return <PageSection title={t("Playback & encoding")} description={description}>
    <Panel title={result.fetching ? t("Loading your settings") : t("Settings unavailable")}>
      {result.fetching ? <AdminSkeleton label={t("Loading playback settings…")} /> : <><EmptyCatalogState title={t("We couldn’t load your playback settings")} body={t("Check the server connection, then try again.")} /><button className="secondary-button" onClick={() => reexecute({ requestPolicy: "network-only" })}>{t("Try again")}</button></>}
    </Panel>
  </PageSection>;

  const applicableStacks = status.stacks.filter(stack => stack.applicable);
  const path = status.recommendation.executionPath;
  const gpuActive = path.stackKind != null && path.mode !== "SOFTWARE_ONLY";
  const gpuReady = applicableStacks.some(stack => stack.validationState === "VALIDATED" && (stack.supportsFullHardware || stack.supportsEncodeOnlyHybrid));
  const disabled = !canManage || busy != null;
  const changed = policyModeDraft !== status.policyMode || forcedStackDraft !== (status.forcedStackKind ?? "") || profileDraft !== (status.encodingProfile ?? "NORMAL");
  const summary = !status.ffmpegBinaryPath ? t("Video conversion is unavailable") : status.validationInProgress ? t("Checking your graphics card…") : gpuActive ? t("GPU ready") : t("CPU ready");
  const explanation = !status.ffmpegBinaryPath ? t("The server’s video tools need attention. See the details below.") : gpuActive
    ? path.mode === "ENCODE_ONLY_HYBRID" ? t("{gpuName} · CPU helps prepare video.", { gpuName: gpuName(path.stackKind!) }) : t("{gpuName} is available for video conversion.", { gpuName: gpuName(path.stackKind!) })
    : status.policyMode === "SOFTWARE_ONLY" ? t("Your processor will handle video conversion.") : t("VOLT will use your processor while a compatible GPU is unavailable.");
  return <PageSection title={t("Playback & encoding")} description={description}>
    <div className="encoding-status"><span className={`encoding-status-icon ${gpuActive ? "is-gpu" : ""}`} aria-hidden="true"><HardwareIcon gpu={gpuActive} /></span><div><strong>{summary}</strong><p>{explanation}</p></div>
      <button className="secondary-button" disabled={disabled || status.validationInProgress} onClick={() => void runAction("check")}>{busy === "check" || status.validationInProgress ? t("Checking…") : t("Check hardware")}</button>
    </div>
    {result.error && <p className="error-card" role="status">{t("Couldn’t refresh the server status. Showing the last received settings.")}</p>}
    <form className="encoding-form" onSubmit={event => { event.preventDefault(); if (changed) void runAction("save"); }}>
      <fieldset disabled={disabled} className="encoding-group"><legend>{t("Use for video conversion")}</legend><p className="muted-copy">{t("Choose which part of your server does the work.")}</p>
        <div className="encoding-options encoding-options--hardware">
          <label className={`encoding-option ${policyModeDraft === "SOFTWARE_ONLY" ? "is-selected" : ""}`}><input type="radio" name="encoding-hardware" value="cpu" checked={policyModeDraft === "SOFTWARE_ONLY"} onChange={() => { setPolicyModeDraft("SOFTWARE_ONLY"); setForcedStackDraft(""); setSaved(false); }} /><HardwareIcon /><span><strong>{t("CPU")}</strong><span>{t("Use your server’s processor.")}</span><small>{t("Works without a graphics card.")}</small></span></label>
          <label className={`encoding-option ${policyModeDraft !== "SOFTWARE_ONLY" ? "is-selected" : ""}`}><input type="radio" name="encoding-hardware" value="gpu" checked={policyModeDraft !== "SOFTWARE_ONLY"} onChange={() => { setPolicyModeDraft("AUTOMATIC"); setForcedStackDraft(""); setSaved(false); }} /><HardwareIcon gpu /><span><strong>{t("GPU")}</strong><span>{t("Use your graphics card when available.")}</span><small>{policyModeDraft === "FORCE_STACK" ? t("A specific GPU is selected. See hardware details.") : gpuReady ? t("Automatically falls back to CPU when needed.") : t("No GPU ready yet. CPU will be used until one is ready.")}</small></span></label>
        </div>
      </fieldset>
      <fieldset disabled={disabled} className="encoding-group"><legend>{t("Encoding preference")}</legend><p className="muted-copy">{t("Choose the balance that suits your server.")}</p><div className="encoding-options encoding-options--profiles">
        {profiles.map(profile => <label key={profile.value} className={`encoding-option encoding-profile ${profileDraft === profile.value ? "is-selected" : ""}`}><input type="radio" name="encoding-profile" value={profile.value} checked={profileDraft === profile.value} onChange={() => { setProfileDraft(profile.value); setSaved(false); }} /><span><strong>{t(profile.title)}{profile.value === "NORMAL" && <small className="encoding-recommended">{t("Recommended")}</small>}</strong><span>{t(profile.description)}</span></span></label>)}
      </div></fieldset>
      <p className="encoding-note">{t("Applies when VOLT converts video for a device. Compatible files play at original quality. Changes take effect for new playback sessions.")}</p>
      {policyModeDraft === "FORCE_STACK" && <p className="encoding-note">{t("This server is set to use {gpuName} only. Automatic selection and CPU fallback are available under Hardware details.", { gpuName: gpuName(forcedStackDraft) })}</p>}
      {localError && <div className="error-card" role="alert">{t("Couldn’t update playback settings. {localError}", { localError })}</div>}
      {saved && <p className="encoding-saved" role="status">{t("Settings saved. New playback sessions will use your choices.")}</p>}
      <div className="encoding-actions"><button className="primary-button" type="submit" disabled={disabled || !changed}>{busy === "save" ? t("Saving…") : t("Save changes")}</button><button className="secondary-button" type="button" disabled={disabled || !changed} onClick={reset}>{t("Discard changes")}</button>{!saved && changed && <span className="muted-copy">{t("Unsaved changes")}</span>}</div>
      {!canManage && <p className="muted-copy">{t("Only a server administrator can change these settings.")}</p>}
    </form>
    <details className="encoding-details"><summary>{rich("Hardware details <span>Devices, checks and troubleshooting</span>", { span: text => <span>{text}</span> })}</summary>
      <p className="field-help">{t("Preset support varies by device. Some hardware already uses its fastest setting in Normal; fixed-function encoders may keep their built-in settings.")}</p>
      <label className="stack encoding-gpu-choice"><span>{t("GPU selection")}</span><select disabled={disabled || policyModeDraft === "SOFTWARE_ONLY"} value={policyModeDraft === "FORCE_STACK" ? forcedStackDraft : ""} onChange={event => { const value = event.currentTarget.value; setForcedStackDraft(value); setPolicyModeDraft(value ? "FORCE_STACK" : "AUTOMATIC"); setSaved(false); }}><option value="">{t("Choose automatically")}</option>{applicableStacks.map(stack => <option key={stack.stackKind} value={stack.stackKind}>{gpuName(stack.stackKind)}</option>)}{forcedStackDraft && !applicableStacks.some(stack => stack.stackKind === forcedStackDraft) && <option value={forcedStackDraft}>{t("{gpuName} (not available)", { gpuName: gpuName(forcedStackDraft) })}</option>}</select></label>
      <p className="field-help">{t("Choosing a specific GPU turns off automatic CPU fallback. Save changes above to apply your choice.")}</p>
      <div className="encoding-device-list">{applicableStacks.map(stack => <article className="encoding-device" key={stack.stackKind}><div><h3>{gpuName(stack.stackKind)}</h3><StatusChip tone={toneForValidationState(stack.validationState)}>{validationLabel(stack.validationState)}</StatusChip>{stack.atCapacity && <StatusChip tone="warn">{t("Busy")}</StatusChip>}{stack.quarantineUntilMs && <StatusChip tone="warn">{t("Temporarily paused")}</StatusChip>}</div><p className="field-help">{[plural(stack.activeWorkers, "{count} active conversion", "{count} active conversions"), stack.softLimit ? t("Up to {softLimit} at once", { softLimit: stack.softLimit }) : "", t("Checked {timestamp}", { timestamp: formatTimestamp(stack.lastValidatedAtMs) })].filter(Boolean).join(" · ")}</p>
        {stack.lastErrorSummary && <p className="field-help encoding-diagnostic">{stack.lastErrorSummary}</p>}
        <details><summary>{t("Supported video formats")}</summary><ul className="encoding-format-list">{stack.decodeProfiles.map(profile => <li key={profile.profileKey}><span>{formatDecodeProfileKey(profile.profileKey)}</span><span>{profile.fullHardwareSupported ? t("GPU ready") : validationLabel(profile.validationState)}</span></li>)}</ul></details>
      </article>)}</div>
      {applicableStacks.length === 0 && <p className="muted-copy">{t("No compatible graphics cards were detected.")}</p>}
      <details className="encoding-technical"><summary>{t("Technical information")}</summary><KeyValueList items={[
        { label: t("Video tools"), value: status.ffmpegBinaryPath ?? t("Not found") },
        { label: t("Version"), value: status.ffmpegVersion ?? t("Unknown") },
        { label: t("Last hardware check"), value: formatTimestamp(status.lastCompletedValidationAtMs) },
        { label: t("Detected devices"), value: status.hostDevices.map(device => device.displayName).join(", ") || t("None") },
        { label: t("Selection details"), value: status.recommendation.summary },
        { label: t("Test media"), value: status.fixtureBundleVersion ?? t("Not available") },
      ]} /></details>
    </details>
  </PageSection>;
}

function gpuName(kind: string): string {
  return ({ QSV: t("Intel graphics"), NVENC: t("NVIDIA graphics"), AMF: t("AMD graphics"), VAAPI: t("Linux graphics"), VIDEOTOOLBOX: t("Apple graphics"), V4L2M2M: t("Video hardware"), RKMPP: t("Rockchip graphics") } as Record<string, string>)[kind] ?? t("Graphics card");
}
function validationLabel(state: string): string {
  return ({ VALIDATED: t("Ready"), PENDING: t("Waiting for a check"), DEGRADED: t("Limited support"), UNAVAILABLE: t("Not available") } as Record<string, string>)[state] ?? t("Not checked");
}
function HardwareIcon({ gpu = false }: { gpu?: boolean }) {
  return <svg viewBox="0 0 32 32" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">{gpu ? <><rect x="4" y="8" width="24" height="16" rx="3" /><circle cx="16" cy="16" r="5" /><path d="M16 11v10M11 16h10M8 24v3m4-3v3m8-3v3m4-3v3M2 6v20" /></> : <><rect x="8" y="8" width="16" height="16" rx="3" /><rect x="12" y="12" width="8" height="8" rx="1" /><path d="M12 3v5m8-5v5M12 24v5m8-5v5M3 12h5m-5 8h5m16-8h5m-5 8h5" /></>}</svg>;
}

function humanizeEnum(value: string): string {
  return value
    .toLowerCase()
    .split("_")
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

function formatDecodeProfileKey(value: string): string {
  switch (value) {
    case "H2648_BIT":
    case "H264_8BIT":
      return "H.264 8-bit";
    case "HEVC8_BIT":
    case "HEVC_8BIT":
      return "HEVC 8-bit";
    case "HEVC10_BIT":
    case "HEVC_10BIT":
      return "HEVC 10-bit";
    case "VP9_PROFILE08_BIT":
    case "VP9_PROFILE0_8BIT":
      return "VP9 Profile 0 8-bit";
    case "AV1_MAIN8_BIT":
    case "AV1_MAIN_8BIT":
      return "AV1 Main 8-bit";
    default:
      return humanizeEnum(value);
  }
}

function toneForValidationState(state: string): "good" | "warn" | "bad" | "accent" | "neutral" {
  if (state === "VALIDATED") {
    return "good";
  }
  if (state === "PENDING") {
    return "accent";
  }
  if (state === "DEGRADED") {
    return "warn";
  }
  if (state === "UNAVAILABLE") {
    return "bad";
  }
  return "neutral";
}
