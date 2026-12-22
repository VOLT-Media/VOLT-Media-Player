import { rich } from "@volt/web-ui";
import { locale, plural, t } from "@volt/web-foundation";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useQuery, type AnyVariables } from "urql";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError, useSession, useSessionClient } from "../session";
import {
  AdminSkeleton,
  EmptyCatalogState,
  PageSection,
  Panel,
  StatusChip,
  formatBytes,
  formatTimestamp,
} from "../ui";
import { ServerFolderPicker } from "./server-folder-picker";
import "./backups.css";

export const ADMIN_BACKUPS_ROUTE = "/admin/backups";

type Frequency = "OFF" | "DAILY" | "WEEKLY";
const WEEKDAYS = ["MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY", "SUNDAY"] as const;

type Settings = {
  frequency: Frequency;
  weekday: (typeof WEEKDAYS)[number];
  hour: number;
  minute: number;
  timezone: string;
  keep: number;
  includeArtwork: boolean;
  directory: string | null;
};

export type Backup = {
  fileName: string;
  sizeBytes: number | string;
  createdAtMs: number | string;
  uploaded: boolean;
  details: {
    serverName: string;
    serverVersion: string;
    trigger: "MANUAL" | "SCHEDULED" | "BEFORE_RESTORE";
    includesArtwork: boolean;
    users: number | string;
    libraries: number | string;
    titles: number | string;
  } | null;
};

type ServerBackups = {
  unsupportedReason: string | null;
  directory: string;
  settings: Settings;
  backups: Backup[];
  running: boolean;
  nextRunAtMs: number | string | null;
  lastError: string | null;
  restorePending: boolean;
  lastRestore: {
    succeeded: boolean;
    backupFileName: string;
    backupCreatedAtMs: number | string;
    finishedAtMs: number | string;
    message: string | null;
  } | null;
  viewerIsOwner: boolean;
};

const BACKUPS_QUERY = `
  query ServerBackups {
    serverBackups {
      unsupportedReason directory running nextRunAtMs lastError restorePending viewerIsOwner
      settings { frequency weekday hour minute timezone keep includeArtwork directory }
      backups {
        fileName sizeBytes createdAtMs uploaded
        details { serverName serverVersion trigger includesArtwork users libraries titles }
      }
      lastRestore { succeeded backupFileName backupCreatedAtMs finishedAtMs message }
    }
  }
`;

const REPORT_RESTORE_FOR_MS = 7 * 24 * 60 * 60 * 1000;

function kindLabel(backup: Backup): string {
  if (backup.uploaded) return t("Uploaded");
  if (backup.details?.trigger === "SCHEDULED") return t("Scheduled");
  if (backup.details?.trigger === "BEFORE_RESTORE") return t("Before a restore");
  return t("Made by hand");
}

function contents(details: NonNullable<Backup["details"]>): string {
  return [
    plural(Number(details.users), "{count} person", "{count} people"),
    plural(Number(details.libraries), "{count} library", "{count} libraries"),
    plural(Number(details.titles), "{count} title", "{count} titles"),
    ...(details.includesArtwork ? [] : [t("no artwork")]),
  ].join(", ");
}

/** 1 January 2024 was a Monday, like the start of the list. */
function weekdayName(day: Settings["weekday"]): string {
  return new Date(2024, 0, 1 + WEEKDAYS.indexOf(day)).toLocaleDateString(locale(), { weekday: "long" });
}

function browserTimezone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
}

/** How many minutes a time zone is ahead of UTC right now. */
function minutesAhead(timezone: string, now: Date): number {
  const parts = Object.fromEntries(new Intl.DateTimeFormat("en-US", {
    timeZone: timezone, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric",
  }).formatToParts(now).map(({ type, value }) => [type, Number(value)]));
  const clock = Date.UTC(parts.year, parts.month - 1, parts.day, parts.hour, parts.minute);
  return Math.round((clock - Math.floor(now.getTime() / 60_000) * 60_000) / 60_000);
}

/** The same schedule on the admin's own clock. The day moves too when the time crosses midnight. */
export function inTimezone(settings: Settings, timezone: string, now = new Date()): Settings {
  if (settings.timezone === timezone) return settings;
  let shift: number;
  try {
    shift = minutesAhead(timezone, now) - minutesAhead(settings.timezone, now);
  } catch {
    return settings; // This browser doesn't know the saved time zone.
  }
  const total = settings.hour * 60 + settings.minute + shift;
  const days = Math.floor(total / 1440);
  const minutes = total - days * 1440;
  const weekday = WEEKDAYS[(WEEKDAYS.indexOf(settings.weekday) + days + 7) % 7];
  return { ...settings, timezone, weekday, hour: Math.floor(minutes / 60), minute: minutes % 60 };
}

export function BackupsPage() {
  const client = useSessionClient();
  const { auth } = useSession();
  const { invalidate } = useInvalidation();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [dialog, setDialog] = useState<{ kind: "download" | "restore" | "delete"; backup: Backup } | null>(null);
  const [restarting, setRestarting] = useState(false);
  const [progress, setProgress] = useState<number | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);

  const [result, refresh] = useQuery<{ serverBackups: ServerBackups }>({
    query: BACKUPS_QUERY,
    requestPolicy: "network-only",
    pause: restarting,
  });
  // A server that is restarting refuses requests; that is not a sign-in problem.
  useHandleGraphqlError(restarting ? null : result.error);
  useReexecuteOnInvalidation(["operations", "jobs"], refresh);
  const data = result.data?.serverBackups;

  const running = data?.running ?? false;
  useEffect(() => {
    if (!running || restarting) return;
    const timer = window.setInterval(() => refresh({ requestPolicy: "network-only" }), 2000);
    return () => window.clearInterval(timer);
  }, [running, restarting, refresh]);

  const mutate = async <T,>(query: string, variables: AnyVariables = {}): Promise<T> => {
    try {
      return await expectGraphqlResult<T, AnyVariables>(client.mutation(query, variables).toPromise());
    } catch (reason) {
      throw new Error(graphqlErrorMessage(reason as Error));
    }
  };

  const run = async (name: string, work: () => Promise<string | null>) => {
    if (busy) return;
    setBusy(name);
    setError(null);
    setNotice(null);
    try {
      setNotice(await work());
      invalidate(["operations", "jobs", "audit"]);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : t("Something went wrong. Try again."));
    } finally {
      setBusy(null);
    }
  };

  const start = () => run("start", async () => {
    await mutate("mutation StartBackup { startBackup }");
    return null;
  });

  const upload = (file: File) => run("upload", async () => {
    setProgress(0);
    try {
      await sendBackup(file, auth.access_token, setProgress);
    } finally {
      setProgress(null);
      if (fileInput.current) fileInput.current.value = "";
    }
    return t("{file} was checked and added to the list.", { file: file.name });
  });

  const saveSettings = (input: Settings) => run("settings", async () => {
    await mutate(`mutation SaveBackupSettings($input: BackupSettingsInput!) {
      saveBackupSettings(input: $input) { frequency }
    }`, { input });
    return t("Backup schedule saved.");
  });

  if (restarting) return <RestartingServer />;

  const recentRestore = data?.lastRestore
    && Date.now() - Number(data.lastRestore.finishedAtMs) < REPORT_RESTORE_FOR_MS
    ? data.lastRestore : null;

  return (
    <PageSection
      title={t("Backups")}
      description={t("Save this server’s accounts, settings, libraries, watch history and artwork, and bring them back when you need them.")}
      actions={data && !data.unsupportedReason ? <div className="row-actions">
        {data.viewerIsOwner && <>
          <input ref={fileInput} type="file" accept=".voltbackup" hidden aria-label={t("Backup file")}
            onChange={(event) => { const file = event.target.files?.[0]; if (file) void upload(file); }} />
          <button type="button" className="secondary-button" disabled={!!busy} onClick={() => fileInput.current?.click()}>
            {progress == null ? t("Upload a backup") : progress < 1 ? t("Uploading… {value}%", { value: Math.floor(progress * 100) }) : t("Checking the file…")}
          </button>
        </>}
        <button type="button" className="primary-button" disabled={!!busy || running} onClick={() => void start()}>
          {running ? t("Backing up…") : t("Back up now")}
        </button>
      </div> : undefined}
    >
      {error && <div className="error-card" role="alert">{error}</div>}
      {notice && <div className="notice-card" role="status">{notice}</div>}
      {result.error && !data && <div className="error-card" role="alert">{result.error.message}</div>}
      {data?.lastError && !running && <div className="error-card" role="alert">
        {t("The last backup did not work. {lastError}", { lastError: data.lastError })}
      </div>}
      {data?.restorePending && <div className="notice-card" role="status">
        {t("A restore is ready. It takes effect the next time the server starts.")}
      </div>}
      {recentRestore && (recentRestore.succeeded
        ? <div className="notice-card" role="status">
            {t("This server was restored on {timestamp} from the backup made on {timestamp2}.", { timestamp: formatTimestamp(recentRestore.finishedAtMs), timestamp2: formatTimestamp(recentRestore.backupCreatedAtMs) })}
          </div>
        : <div className="error-card" role="alert">
            {t("The restore on {timestamp} did not work, so the server kept its own data. {message}", { timestamp: formatTimestamp(recentRestore.finishedAtMs), message: recentRestore.message })}
          </div>)}

      {!data ? !result.error && <AdminSkeleton label={t("Loading backups…")} />
        : data.unsupportedReason ? <EmptyCatalogState title={t("Back up with PostgreSQL")} body={data.unsupportedReason} />
        : <>
          <Panel title={t("Saved backups")}>
            {data.backups.length === 0
              ? <EmptyCatalogState title={t("No backups yet")} body={t("Choose “Back up now” to make the first one.")} />
              : <BackupTable backups={data.backups} owner={data.viewerIsOwner} disabled={!!busy || running}
                  onChoose={(kind, backup) => { setError(null); setNotice(null); setDialog({ kind, backup }); }} />}
            <p className="field-help">{rich("Kept in {folder}. Download a copy to another device now and then, in case this computer’s drive fails. Backups don’t include your media files or recordings.", { folder: <code>{data.directory}</code> })}</p>
          </Panel>
          <ScheduleForm key={JSON.stringify(data.settings)} data={data} accessToken={auth.access_token ?? null}
            saving={busy === "settings"} onSave={saveSettings} />
        </>}

      {dialog?.kind === "delete" && <ConfirmDialog title={t("Delete this backup?")} action={t("Delete backup")} busyLabel={t("Deleting…")}
        onClose={() => setDialog(null)}
        onConfirm={async () => {
          await mutate("mutation DeleteBackup($fileName: String!) { deleteBackup(fileName: $fileName) }", { fileName: dialog.backup.fileName });
          invalidate(["operations", "audit"]);
        }}>{rich("The backup from {date} will be gone for good.", { date: <strong>{formatTimestamp(dialog.backup.createdAtMs)}</strong> })}</ConfirmDialog>}
      {dialog?.kind === "download" && <ConfirmDialog title={t("Download this backup")} action={t("Download")} busyLabel={t("Preparing…")} password
        onClose={() => setDialog(null)}
        onConfirm={async (password) => {
          const answer = await mutate<{ createBackupDownload: string }>(
            "mutation CreateBackupDownload($fileName: String!, $password: String!) { createBackupDownload(fileName: $fileName, password: $password) }",
            { fileName: dialog.backup.fileName, password });
          const link = document.createElement("a");
          link.href = answer.createBackupDownload;
          link.download = dialog.backup.fileName;
          link.click();
        }}>
        {t("The file holds everyone’s accounts and this server’s secret keys. Keep it somewhere only you can open.")}
      </ConfirmDialog>}
      {dialog?.kind === "restore" && <ConfirmDialog title={t("Restore this backup?")} action={t("Restore and restart")} busyLabel={t("Checking the backup…")} password danger
        onClose={() => setDialog(null)}
        onConfirm={async (password) => {
          await mutate(
            "mutation RestoreBackup($fileName: String!, $password: String!) { restoreBackup(fileName: $fileName, password: $password) }",
            { fileName: dialog.backup.fileName, password });
          setRestarting(true);
        }}>{dialog.backup.details
          ? rich("Everything on this server goes back to how it was on {date} on “{server}”.", { date: <strong>{formatTimestamp(dialog.backup.createdAtMs)}</strong>, server: dialog.backup.details.serverName })
          : rich("Everything on this server goes back to how it was on {date}.", { date: <strong>{formatTimestamp(dialog.backup.createdAtMs)}</strong> })}{" "}
        {t("Anything playing will stop while the server restarts, and people sign in with the passwords they had then. VOLT first saves the current data as another backup.")}
      </ConfirmDialog>}
    </PageSection>
  );
}

function BackupTable({ backups, owner, disabled, onChoose }: {
  backups: Backup[];
  owner: boolean;
  disabled: boolean;
  onChoose: (kind: "download" | "restore" | "delete", backup: Backup) => void;
}) {
  return <div className="table-shell">
    <table className="responsive-table backups-table" role="table" aria-label={t("Saved backups")}>
      <thead role="rowgroup"><tr role="row">
        <th role="columnheader" scope="col">{t("Made")}</th>
        <th role="columnheader" scope="col">{t("Contents")}</th>
        <th role="columnheader" scope="col">{t("Size")}</th>
        <th role="columnheader" scope="col">{t("Actions")}</th>
      </tr></thead>
      <tbody role="rowgroup">{backups.map((backup) => {
        const made = formatTimestamp(backup.createdAtMs);
        return <tr role="row" key={backup.fileName}>
          <td role="cell" data-label={t("Made")}><div className="table-stack"><strong>{made}</strong><span>{kindLabel(backup)}</span></div></td>
          <td role="cell" data-label={t("Contents")}>{backup.details
            ? <div className="table-stack"><span>{contents(backup.details)}</span><span>{t("{serverName}, VOLT {serverVersion}", { serverName: backup.details.serverName, serverVersion: backup.details.serverVersion })}</span></div>
            : <div className="table-stack"><StatusChip tone="bad">{t("Can’t be read")}</StatusChip><span>{t("{fileName} is damaged or isn’t a VOLT backup.", { fileName: backup.fileName })}</span></div>}</td>
          <td role="cell" data-label={t("Size")}>{formatBytes(Number(backup.sizeBytes))}</td>
          <td role="cell" data-label={t("Actions")}><div className="row-actions">
            {owner && backup.details && <>
              <button type="button" className="secondary-button" disabled={disabled} aria-label={t("Restore the backup from {made}", { made })} onClick={() => onChoose("restore", backup)}>{t("Restore")}</button>
              <button type="button" className="secondary-button" disabled={disabled} aria-label={t("Download the backup from {made}", { made })} onClick={() => onChoose("download", backup)}>{t("Download")}</button>
            </>}
            <button type="button" className="secondary-button" disabled={disabled} aria-label={t("Delete the backup from {made}", { made })} onClick={() => onChoose("delete", backup)}>{t("Delete")}</button>
          </div></td>
        </tr>;
      })}</tbody>
    </table>
    {!owner && <p className="permission-note">{t("Only the server owner can download, upload or restore backups.")}</p>}
  </div>;
}

function ScheduleForm({ data, accessToken, saving, onSave }: {
  data: ServerBackups;
  accessToken: string | null;
  saving: boolean;
  onSave: (settings: Settings) => void;
}) {
  const [draft, setDraft] = useState(() => inTimezone(data.settings, browserTimezone()));
  const [browsing, setBrowsing] = useState(false);
  const change = (next: Partial<Settings>) => setDraft((current) => ({ ...current, ...next }));
  const on = draft.frequency !== "OFF";
  const time = `${String(draft.hour).padStart(2, "0")}:${String(draft.minute).padStart(2, "0")}`;
  const paused = data.settings.frequency !== "OFF" && data.nextRunAtMs == null && !data.running;

  return <Panel title={t("Automatic backups")}>
    <form className="backup-schedule" onSubmit={(event) => { event.preventDefault(); onSave(draft); }}>
      <p className="muted-copy" role="status">{paused
        ? t("Automatic backups are turned off in Tasks. Save the schedule to turn them back on.")
        : data.nextRunAtMs != null ? t("Next backup: {timestamp}. If the server is off then, it runs when the server starts.", { timestamp: formatTimestamp(data.nextRunAtMs) })
        : data.running ? t("A backup is running now.") : t("Automatic backups are off.")}</p>
      <div className="backup-schedule__row">
        <label>{t("How often")}<select value={draft.frequency} onChange={(event) => change({ frequency: event.target.value as Frequency })}>
          <option value="DAILY">{t("Every day")}</option>
          <option value="WEEKLY">{t("Every week")}</option>
          <option value="OFF">{t("Never")}</option>
        </select></label>
        {draft.frequency === "WEEKLY" && <label>{t("Day")}<select value={draft.weekday} onChange={(event) => change({ weekday: event.target.value as Settings["weekday"] })}>
          {WEEKDAYS.map((day) => <option key={day} value={day}>{weekdayName(day)}</option>)}
        </select></label>}
        {on && <>
          <label>{t("Time")}<input type="time" required value={time} onChange={(event) => {
            const [hour, minute] = event.target.value.split(":").map(Number);
            if (Number.isInteger(hour) && Number.isInteger(minute)) change({ hour, minute });
          }} /></label>
          <label>{t("Backups to keep")}<input type="number" required min={1} max={365} value={draft.keep || ""}
            onChange={(event) => change({ keep: event.target.valueAsNumber || 0 })} /></label>
        </>}
      </div>
      {on && <p className="field-help">{draft.timezone === browserTimezone() ? t("The time is in your time zone, {zone}.", { zone: draft.timezone.replaceAll("_", " ") }) : t("The time is in {zone}.", { zone: draft.timezone.replaceAll("_", " ") })}{" "}{t("Only automatic backups are cleared away; the ones you make or upload stay.")}</p>}
      <label className="toggle-row">
        <input type="checkbox" role="switch" checked={draft.includeArtwork} onChange={(event) => change({ includeArtwork: event.target.checked })} />
        <span><strong>{t("Include artwork")}</strong><span className="muted-copy">{t("Makes the file larger. Without it, posters are missing after a move to a new computer. Pictures people upload are always included.")}</span></span>
      </label>
      <label>{t("Backup folder")}<input value={draft.directory ?? ""} placeholder={data.settings.directory ? t("Standard folder") : data.directory}
        disabled={!data.viewerIsOwner} spellCheck={false} aria-describedby="backup-folder-help"
        onChange={(event) => change({ directory: event.target.value || null })} /></label>
      <p className="field-help" id="backup-folder-help">{data.viewerIsOwner
        ? t("Leave empty for the standard folder, or choose one on another drive. Backups already made stay where they are.")
        : t("Only the server owner can change the folder.")}</p>
      {data.viewerIsOwner && (browsing
        ? <ServerFolderPicker accessToken={accessToken} onClose={() => setBrowsing(false)} onSelect={(path) => { change({ directory: path }); setBrowsing(false); }} />
        : <div><button type="button" className="secondary-button" onClick={() => setBrowsing(true)}>{t("Browse folders")}</button></div>)}
      <div><button type="submit" className="primary-button" disabled={saving}>{saving ? t("Saving…") : t("Save schedule")}</button></div>
    </form>
  </Panel>;
}

function ConfirmDialog({ title, action, busyLabel, password = false, danger = !password, children, onClose, onConfirm }: {
  title: string;
  action: string;
  busyLabel: string;
  password?: boolean;
  danger?: boolean;
  children: ReactNode;
  onClose: () => void;
  onConfirm: (password: string) => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    return () => { previous?.focus(); };
  }, []);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (pending) return;
    setPending(true);
    setError(null);
    try {
      await onConfirm(value);
      onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : t("Something went wrong. Try again."));
      setPending(false);
    }
  };
  return <dialog ref={dialog} className="library-dialog" aria-labelledby="backup-dialog-title" aria-describedby="backup-dialog-text"
    onCancel={(event) => { event.preventDefault(); if (!pending) onClose(); }}>
    <form className="backup-dialog" onSubmit={(event) => void submit(event)}>
      <h2 id="backup-dialog-title">{title}</h2>
      <p className="muted-copy" id="backup-dialog-text">{children}</p>
      {password && <div className="dialog-fields"><label>{t("Your password")}
        <input type="password" autoComplete="current-password" autoFocus required value={value} disabled={pending} onChange={(event) => setValue(event.target.value)} />
      </label></div>}
      {error && <div className="error-card" role="alert">{error}</div>}
      <div className="dialog-actions">
        <button type="button" className="secondary-button" disabled={pending} onClick={onClose}>{t("Cancel")}</button>
        <button type="submit" className={danger ? "secondary-button secondary-button--danger" : "primary-button"} disabled={pending}>{pending ? busyLabel : action}</button>
      </div>
    </form>
  </dialog>;
}

/** Waits for the restored server, then opens the admin app afresh. */
function RestartingServer() {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const abort = new AbortController();
    const started = Date.now();
    const check = async () => {
      try {
        const response = await fetch("/health", { cache: "no-store", signal: abort.signal });
        if (response.ok) {
          window.location.assign(ADMIN_BACKUPS_ROUTE);
          return;
        }
      } catch { /* Still restarting. */ }
      if (abort.signal.aborted) return;
      if (Date.now() - started > 60_000) setSlow(true);
      timer = window.setTimeout(() => void check(), 1500);
    };
    // The server answers the restore request first and stops just after that.
    let timer = window.setTimeout(() => void check(), 4000);
    return () => { abort.abort(); window.clearTimeout(timer); };
  }, []);
  return <PageSection title={t("Restoring your server")} description={t("The backup is good. The server is restarting with its data.")}>
    <div className="notice-card" role="status">
      {slow
        ? t("This is taking longer than usual. This page keeps checking. If nothing changes, look at the VOLT server’s window or log on its computer.")
        : t("This page opens again by itself when the server is ready. You may need to sign in with an account from the backup.")}
    </div>
  </PageSection>;
}

/** XMLHttpRequest, because fetch cannot report how much of an upload has been sent. */
function sendBackup(file: File, accessToken: string | null | undefined, onProgress: (sent: number) => void): Promise<void> {
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest();
    request.open("POST", "/api/volt/backups/upload");
    request.withCredentials = true;
    if (accessToken) request.setRequestHeader("Authorization", `Bearer ${accessToken}`);
    request.setRequestHeader("Content-Type", "application/octet-stream");
    request.upload.onprogress = (event) => { if (event.lengthComputable) onProgress(event.loaded / event.total); };
    request.onload = () => {
      if (request.status === 200) return resolve();
      let message = t("The backup could not be uploaded.");
      try { message = JSON.parse(request.responseText).message || message; } catch { /* Not a VOLT answer. */ }
      reject(new Error(message));
    };
    request.onerror = () => reject(new Error(t("The connection to the server was lost during the upload.")));
    request.send(file);
  });
}
