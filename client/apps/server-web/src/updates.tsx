import { rich } from "@volt/web-ui";
import { msg, t } from "@volt/web-foundation";
import { useState } from "react";
import { Link } from "react-router-dom";
import { useQuery } from "urql";

import { expectGraphqlResult, graphqlErrorMessage } from "./graphql";
import { useSessionClient } from "./session";
import { AdminSkeleton, EmptyCatalogState, KeyValueList, PageSection, Panel, formatTimestamp } from "./ui";

export const ADMIN_ABOUT_ROUTE = "/admin/about";

const FIELDS = "currentVersion available { version url publishedAt } checksEnabled checksLockedOff lastCheckedAtMs lastError packageKind";
export const UPDATE_STATUS_QUERY = `query ServerUpdateStatus { serverUpdateStatus { ${FIELDS} } }`;
const CHECK_NOW = `mutation CheckForServerUpdates { status: checkForServerUpdates { ${FIELDS} } }`;
const SET_CHECKS = `mutation SetServerUpdateChecks($enabled: Boolean!) { status: setServerUpdateChecks(enabled: $enabled) { ${FIELDS} } }`;

export type UpdateStatus = {
  currentVersion: string;
  available: { version: string; url: string; publishedAt: string | null } | null;
  checksEnabled: boolean;
  checksLockedOff: boolean;
  lastCheckedAtMs: string | number | null;
  lastError: string | null;
  packageKind: string;
};

const STEPS: Record<string, string> = {
  docker: msg("Pull the new image, then recreate the container with the same data volume."),
  windows: msg("Quit VOLT Server from the system tray, then run the new installer. It updates the version you have."),
  macos: msg("Stop the server, then replace the VOLT Server folder with the new one."),
};

export function useUpdateStatus(paused = false) {
  return useQuery<{ serverUpdateStatus: UpdateStatus }>({ query: UPDATE_STATUS_QUERY, pause: paused, requestPolicy: "cache-and-network" });
}

/** Shown on the overview only when there is something to act on. */
export function UpdateNotice() {
  const [result] = useUpdateStatus();
  const available = result.data?.serverUpdateStatus.available;
  if (!available) return null;
  return <p className="update-notice" role="status">
    <span><strong>{t("VOLT {version} is available.", { version: available.version })}</strong> {t("This server runs {version}.", { version: result.data?.serverUpdateStatus.currentVersion })}</span>
    <Link className="secondary-button" to={ADMIN_ABOUT_ROUTE}>{t("See how to update")}</Link>
  </p>;
}

export function AboutPage({ canManage }: { canManage: boolean }) {
  const client = useSessionClient();
  const [result, reexecute] = useUpdateStatus();
  const [busy, setBusy] = useState<"check" | "setting" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const status = result.data?.serverUpdateStatus;
  const steps = STEPS[status?.packageKind ?? ""] ?? msg("Stop the server, then replace it with the new version.");

  async function run(action: "check" | "setting", mutation: string, variables: object) {
    setBusy(action);
    setError(null);
    try {
      await expectGraphqlResult(client.mutation(mutation, variables).toPromise());
      reexecute({ requestPolicy: "network-only" });
    } catch (failure) {
      setError(graphqlErrorMessage(failure as Error));
    } finally {
      setBusy(null);
    }
  }

  return <PageSection title={t("About & updates")} description={t("This server’s version, updates, and the open-source software it includes.")}>
    <Panel title={t("Updates")}>
      {!status ? result.fetching ? <AdminSkeleton label={t("Loading version details…")} rows={2} />
        : <EmptyCatalogState title={t("Version details are unavailable")} body={t("Check the server connection, then refresh this page.")} />
      : <div className="about-updates">
        {status.available ? <div className="update-available">
          <h3>{t("VOLT {version} is available", { version: status.available.version })}</h3>
          <p>{t(steps)} {t("Your libraries, users and settings are kept.")}</p>
          <a className="primary-button" href={status.available.url} target="_blank" rel="noreferrer">{t("Release notes and downloads")}</a>
        </div> : <p role="status">{status.lastError && !status.lastCheckedAtMs ? t("VOLT hasn’t been able to check for updates yet.")
          : status.lastCheckedAtMs ? t("No newer version was found at the last check.")
          : status.checksEnabled ? t("VOLT checks shortly after it starts, then once a day.") : t("Automatic update checks are off.")}</p>}
        <KeyValueList items={[
          { label: t("This server"), value: `VOLT ${status.currentVersion}` },
          { label: t("Last checked"), value: status.lastCheckedAtMs ? formatTimestamp(status.lastCheckedAtMs) : t("Not yet") },
        ]} />
        {(error ?? status.lastError) && <p className="error-card" role="alert">{error ?? status.lastError}</p>}
        {status.checksLockedOff ? <p className="field-help">{t("Update checks are switched off by this server’s VOLT_UPDATE_CHECK_ENABLED setting.")}</p>
        : canManage && <>
          <label className="toggle-row">
            <input type="checkbox" checked={status.checksEnabled} disabled={busy !== null}
              onChange={event => void run("setting", SET_CHECKS, { enabled: event.target.checked })} />
            <span><strong>{t("Check for updates automatically")}</strong>
              <small className="field-help">{t("Once a day, the server asks GitHub for VOLT’s release list. It sends nothing about you, your libraries or your users. Updates are never installed for you.")}</small></span>
          </label>
          <div className="row-actions"><button className="secondary-button" type="button" disabled={busy !== null}
            onClick={() => void run("check", CHECK_NOW, {})}>{busy === "check" ? t("Checking…") : t("Check now")}</button></div>
        </>}
      </div>}
    </Panel>
    <Panel title={t("Licences")}>
      <p>{t("VOLT includes software made by other people. Their licences, and where to get their source code, are listed in the notices.")}</p>
      <a className="secondary-button" href={`${import.meta.env.BASE_URL}THIRD-PARTY-NOTICES.txt`} target="_blank" rel="noreferrer">{t("Third-party notices")}</a>
    </Panel>
  </PageSection>;
}
