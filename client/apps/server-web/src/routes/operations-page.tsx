import { rich } from "@volt/web-ui";
import { AdminSkeleton } from "../ui";
import { StreamingAnalytics } from "./streaming-analytics";
import { Link } from "react-router-dom";
import { useEffect, useMemo, useState } from "react";
import { ResourceGraph } from "./resource-graph";
import { useQuery } from "urql";

import { ADMIN_HARDWARE_ACCELERATION_ROUTE, type AuthSnapshot, locale, t } from "@volt/web-foundation";

import { canManageOperations } from "../permissions";
import { DashboardSummary } from "./dashboard-summary";
import { useDomainVersion, useReexecuteOnInvalidation } from "../invalidation";
import { problemAttention, useServerProblems } from "../server-problems";
import { useHandleGraphqlError } from "../session";
import { MediaToolsNotice } from "../media-tools";
import { UpdateNotice } from "../updates";
import {
  EmptyCatalogState,
  KeyValueList,
  PageSection,
  Panel,
  StatusChip,
  formatBytes,
  formatTimestamp,
} from "../ui";

const OPERATIONS_DASHBOARD_QUERY = `
  query LoadOperationsDashboard {
    operationsDashboard {
      generatedAtMs
      resources {
        cpuPercent
        voltCpuPercent
        voltMemoryUsedBytes
        memoryUsedBytes
        memoryTotalBytes
        diskUsedBytes
        diskTotalBytes
        rxBytesPerSec
        txBytesPerSec
      }
      requests {
        requestsPerMinute
        errorsPerMinute
        p50DurationMs
        p95DurationMs
      }
      health {
        databaseOk
        samplerHealthy
        exporterEnabled
        lastSamplerErrorAtMs
        lastSuccessfulFlushAtMs
      }
      streaming {
        activeDirectFileSessions
        activeHlsRemuxSessions
        activeHlsTranscodeSessions
        activeHlsWorkers
        workerLimit
        workspaceUsageBytes
        workspaceBudgetBytes
        hlsWorkerReadyLatencyMs
        transcodeStartsTotal
        transcodeFailuresTotal
        seekRestartsTotal
        seekArtifactsReady
        seekArtifactsPending
        seekArtifactsFailed
        seekArtifactFailuresTotal
        workerCapacityRejectionsTotal
        subtitleArtifactFailuresTotal
        hlsWorkspaceCleanupsTotal
      }
    }
  }
`;

const OPERATIONS_HISTORY_QUERY = `
  query LoadOperationsHistories($input: OperationsHistoryInputType!) {
    resourceHistory(input: $input) {
      resolution
      points {
        occurredAtMs
        cpuPercent
        voltCpuPercent
        voltMemoryUsedBytes
        memoryUsedBytes
        memoryTotalBytes
        diskUsedBytes
        rxBytesPerSec
        txBytesPerSec
      }
    }
    requestHistory(input: $input) {
      resolution
      points {
        occurredAtMs
        requestCount
        errorCount
        averageDurationMs
        minDurationMs
        maxDurationMs
      }
    }
    searchStatus {
      state
      backendKind
      activeGenerationId
      schemaVersion
      lastSuccessfulSyncAtMs
      lastSuccessfulRebuildAtMs
      lastErrorCode
      lastErrorSummary
    }
  }
`;

// Queried separately so a provider-status failure never hides the rest of the page.
const METADATA_PROVIDER_STATUS_QUERY = `
  query LoadMetadataProviderStatus {
    metadataProviderStatus {
      provider
      state
      healthy
      baseUrlConfigured
      registrationSecretEmbedded
      enrolled
      lastRegistrationAttemptAtMs
      lastRegistrationErrorCode
      lastRegistrationErrorSummary
      message
    }
  }
`;

type MetadataProviderStatusData = {
  metadataProviderStatus: {
    provider: string;
    state: string;
    healthy: boolean;
    baseUrlConfigured: boolean;
    registrationSecretEmbedded: boolean;
    enrolled: boolean;
    lastRegistrationAttemptAtMs: number | null;
    lastRegistrationErrorCode: string | null;
    lastRegistrationErrorSummary: string | null;
    message: string;
  };
};

type OperationsDashboardData = {
  operationsDashboard: {
    generatedAtMs: number;
    resources: {
      cpuPercent: number;
      voltCpuPercent: number | null;
      voltMemoryUsedBytes: number | null;
      memoryUsedBytes: number;
      memoryTotalBytes: number;
      diskUsedBytes: number;
      diskTotalBytes: number;
      rxBytesPerSec: number;
      txBytesPerSec: number;
    };
    requests: {
      requestsPerMinute: number;
      errorsPerMinute: number;
      p50DurationMs: number;
      p95DurationMs: number;
    };
    health: {
      databaseOk: boolean;
      samplerHealthy: boolean;
      exporterEnabled: boolean;
      lastSamplerErrorAtMs: number | null;
      lastSuccessfulFlushAtMs: number | null;
    };
    streaming: {
      activeDirectFileSessions: number;
      activeHlsRemuxSessions: number;
      activeHlsTranscodeSessions: number;
      activeHlsWorkers: number;
      workerLimit: number | null;
      workspaceUsageBytes: number;
      workspaceBudgetBytes: number;
      hlsWorkerReadyLatencyMs: number | null;
      transcodeStartsTotal: number;
      transcodeFailuresTotal: number;
      seekRestartsTotal: number;
      seekArtifactsReady: number;
      seekArtifactsPending: number;
      seekArtifactsFailed: number;
      seekArtifactFailuresTotal: number;
      workerCapacityRejectionsTotal: number;
      subtitleArtifactFailuresTotal: number;
      hlsWorkspaceCleanupsTotal: number;
    };
  };
};

type OperationsHistoryData = {
  resourceHistory: {
    points: Array<{
      occurredAtMs: number;
      cpuPercent: number;
      voltCpuPercent: number | null;
      voltMemoryUsedBytes: number | null;
      memoryUsedBytes: number;
      memoryTotalBytes: number;
      diskUsedBytes: number;
      rxBytesPerSec: number;
      txBytesPerSec: number;
    }>;
  };
  requestHistory: {
    resolution: string;
    points: Array<{
      occurredAtMs: number;
      requestCount: number;
      errorCount: number;
      averageDurationMs: number;
      minDurationMs: number;
      maxDurationMs: number;
    }>;
  };
  searchStatus: {
    state: string;
    backendKind: string;
    activeGenerationId: number;
    schemaVersion: number;
    lastSuccessfulSyncAtMs: number | null;
    lastSuccessfulRebuildAtMs: number | null;
    lastErrorCode: string | null;
    lastErrorSummary: string | null;
  };
};

export function OperationsPage({ auth }: { auth: AuthSnapshot }) {
  const [hours, setHours] = useState(1);
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 10_000); return () => clearInterval(timer); }, []);
  const serverProblems = useServerProblems(auth);
  const operationsRevision = useDomainVersion("operations");
  const searchRevision = useDomainVersion("search");
  const input = useMemo(
    () => ({
      startMs: now - hours * 3_600_000,
      endMs: now,
    }),
    [operationsRevision, searchRevision, now, hours],
  );

  const [dashboardResult, reexecuteDashboard] = useQuery<OperationsDashboardData>({
    query: OPERATIONS_DASHBOARD_QUERY,
    requestPolicy: "network-only",
  });
  const [historyResult, reexecuteHistory] = useQuery<OperationsHistoryData>({
    query: OPERATIONS_HISTORY_QUERY,
    variables: { input },
    requestPolicy: "network-only",
  });

  const [metadataProviderResult, reexecuteMetadataProvider] = useQuery<MetadataProviderStatusData>({
    query: METADATA_PROVIDER_STATUS_QUERY,
    requestPolicy: "network-only",
  });

  useEffect(() => { reexecuteDashboard({ requestPolicy: "network-only" }); }, [now, reexecuteDashboard]);
  useHandleGraphqlError(dashboardResult.error, historyResult.error);
  useReexecuteOnInvalidation(["operations"], reexecuteMetadataProvider);
  useReexecuteOnInvalidation(["operations"], reexecuteDashboard);
  useReexecuteOnInvalidation(["operations", "search"], reexecuteHistory);

  if (dashboardResult.fetching && !dashboardResult.data) {
    return (
      <PageSection
        title={t("Dashboard")}
        description={t("What’s happening on your server right now.")}
      >
        <Panel title={t("Loading your server")}>
          <AdminSkeleton label={t("Loading server overview…")} />
        </Panel>
      </PageSection>
    );
  }

  const metadataProvider = metadataProviderResult.data?.metadataProviderStatus;
  const dashboard = dashboardResult.data?.operationsDashboard;
  const histories = historyResult.data;
  if (!dashboard || !histories) {
    return (
      <PageSection
        title={t("Dashboard")}
        description={t("What’s happening on your server right now.")}
      >
        <DashboardSummary auth={auth} />
        <EmptyCatalogState
          title={t("Server statistics are unavailable")}
          body={t("We couldn’t load server performance just now. Try refreshing this page.")}
        />
      </PageSection>
    );
  }

  const memoryPercent = dashboard.resources.memoryTotalBytes > 0 ? dashboard.resources.memoryUsedBytes / dashboard.resources.memoryTotalBytes * 100 : null;
  const { diskTotalBytes, diskUsedBytes } = dashboard.resources;
  const problems = [
    ...(dashboard.health.databaseOk ? [] : [{ text: t("The database isn’t responding.") }]),
    ...(dashboard.health.samplerHealthy ? [] : [{ text: t("Performance monitoring has stopped working.") }]),
    ...serverProblems.map(problem => problemAttention(problem, auth)),
    ...(diskTotalBytes > 0 && diskUsedBytes / diskTotalBytes > .95 && !serverProblems.some(problem => problem.code === "low_disk")
      ? [{ text: t("Storage is almost full: {bytes} left.", { bytes: formatBytes(diskTotalBytes - diskUsedBytes) }) }] : []),
  ];
  return (
    <PageSection title={t("Dashboard")} description={t("What’s happening on your server right now.")} actions={<div className="spec-filters" role="group" aria-label={t("Statistics time range")}>{[[1,t("Last hour")],[24,t("{count} hours", { count: 24 })],[168,t("{count} days", { count: 7 })],[720,t("{count} days", { count: 30 })]].map(([value,label]) => <button key={value} aria-pressed={hours === value} onClick={() => setHours(Number(value))}>{label}</button>)}</div>}>
      <MediaToolsNotice />
      <UpdateNotice />
      <DashboardSummary auth={auth} problems={problems} />
      <StreamingAnalytics hours={hours} canStop={canManageOperations(auth)} systemUploadPoints={histories.resourceHistory.points}>
        <>
          <ResourceGraph title={t("Processor")} value={`${dashboard.resources.cpuPercent.toFixed(1)}%`}
            voltValue={dashboard.resources.voltCpuPercent == null ? t("Collecting…") : `${dashboard.resources.voltCpuPercent.toFixed(1)}%`}
            detail={t("Share of your processor’s total capacity")}
            points={histories.resourceHistory.points.map(point => ({ occurredAtMs: Number(point.occurredAtMs), value: point.cpuPercent, voltValue: point.voltCpuPercent }))} />
          <ResourceGraph title={t("Memory")} value={memoryPercent == null ? t("Unavailable") : `${formatBytes(dashboard.resources.memoryUsedBytes)} · ${memoryPercent.toFixed(0)}%`}
            voltValue={dashboard.resources.voltMemoryUsedBytes == null ? t("Collecting…") : formatBytes(Number(dashboard.resources.voltMemoryUsedBytes))}
            detail={t("{bytes} installed on this machine", { bytes: formatBytes(dashboard.resources.memoryTotalBytes) })}
            points={histories.resourceHistory.points.filter(point => point.memoryTotalBytes > 0).map(point => ({ occurredAtMs: Number(point.occurredAtMs), value: point.memoryUsedBytes / point.memoryTotalBytes * 100, voltValue: point.voltMemoryUsedBytes == null ? null : Number(point.voltMemoryUsedBytes) / Number(point.memoryTotalBytes) * 100 }))} />
          <article className="resource-graph storage-monitor"><h3>{t("Storage")}</h3><p>{t("{used} used of {total}", { used: formatBytes(dashboard.resources.diskUsedBytes), total: formatBytes(dashboard.resources.diskTotalBytes) })}</p>
            {dashboard.resources.diskTotalBytes > 0 && <meter aria-label={t("Disk space used")} value={dashboard.resources.diskUsedBytes} max={dashboard.resources.diskTotalBytes} />}
            <strong>{t("{bytes} free", { bytes: formatBytes(Math.max(0, dashboard.resources.diskTotalBytes - dashboard.resources.diskUsedBytes)) })}</strong></article>
        </>
        <p className="field-help resource-explanation">{t("System includes all apps, including Volt. Volt includes the server and its media workers. Both graphs use the whole machine’s capacity; older history may not have Volt measurements.")}</p>
      </StreamingAnalytics>
      <details className="overview-technical"><summary>{rich("Server details <span>Storage, playback and diagnostics</span>", { span: text => <span>{text}</span> })}</summary>
        {metadataProvider && !metadataProvider.healthy && <p className="error-card" role="status">{t("Metadata needs attention: {message}", { message: metadataProvider.message })}</p>}
        <p className="field-help">{t("Last updated {date}", { date: new Date(Number(dashboard.generatedAtMs)).toLocaleTimeString(locale()) })}</p>
        <div className="panel-grid panel-grid--operations">
          <Panel title={t("Storage & playback")}><KeyValueList items={[
            { label: t("Storage used"), value: t("{used} of {total}", { used: formatBytes(dashboard.resources.diskUsedBytes), total: formatBytes(dashboard.resources.diskTotalBytes) }) },
            { label: t("Playing at original quality"), value: Number(dashboard.streaming.activeDirectFileSessions) + Number(dashboard.streaming.activeHlsRemuxSessions) },
            { label: t("Converting for devices"), value: dashboard.streaming.activeHlsTranscodeSessions },
            { label: t("Temporary video files"), value: t("{used} of {total}", { used: formatBytes(dashboard.streaming.workspaceUsageBytes), total: formatBytes(dashboard.streaming.workspaceBudgetBytes) }) },
            { label: t("Playback startup failures"), value: dashboard.streaming.transcodeFailuresTotal },
            { label: t("Seek preparation"), value: t("{ready} ready · {waiting} waiting · {failed} failed", { ready: dashboard.streaming.seekArtifactsReady, waiting: dashboard.streaming.seekArtifactsPending, failed: dashboard.streaming.seekArtifactsFailed }) },
          ]} /><Link className="secondary-button" to={ADMIN_HARDWARE_ACCELERATION_ROUTE}>{t("Playback & encoding settings")}</Link></Panel>
          <Panel title={t("Services")}><div className="status-strip"><StatusChip tone={dashboard.health.databaseOk ? "good" : "bad"}>{dashboard.health.databaseOk ? t("Database connected") : t("Database unavailable")}</StatusChip><StatusChip tone={dashboard.health.samplerHealthy ? "good" : "bad"}>{dashboard.health.samplerHealthy ? t("Monitoring working") : t("Monitoring needs attention")}</StatusChip></div><KeyValueList items={[
            { label: t("Metadata"), value: metadataProvider ? metadataProvider.healthy ? t("Connected to SMG") : metadataProvider.message : t("Status unavailable") },
            { label: t("Search"), value: histories.searchStatus.state.toLowerCase().replaceAll("_", " ") },
            { label: t("Requests each minute"), value: dashboard.requests.requestsPerMinute.toFixed(0) },
            { label: t("Errors each minute"), value: dashboard.requests.errorsPerMinute.toFixed(0) },
            { label: t("Typical response time"), value: t("{p50DurationMs} ms", { p50DurationMs: dashboard.requests.p50DurationMs.toFixed(0) }) },
            { label: t("Last saved metrics"), value: formatTimestamp(dashboard.health.lastSuccessfulFlushAtMs) },
          ]} /></Panel>
        </div>
      </details>
    </PageSection>
  );
}

