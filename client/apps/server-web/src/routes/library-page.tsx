import { AdminSkeleton } from "../ui";
import { AddLibraryDialog, DeleteLibraryDialog, libraryKinds } from "./add-library-dialog";
import {
  createManagedLibrary,
  deleteManagedLibrary,
  updateManagedLibrary,
  type ManagedLibrary,
} from "./library-management";
import { OtherLibraryVideos } from "./other-library-videos";
import { useDeferredValue, useEffect, useMemo, useState } from "react";
import { useQuery, type AnyVariables } from "urql";

import type { AuthSnapshot, DataDomain, MediaSource } from "@volt/web-foundation";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useInvalidation, useJobEvents, useReexecuteOnInvalidation } from "../invalidation";
import { canManageLibrary, canManageOperations, canReadOperations } from "../permissions";
import { useHandleGraphqlError, useSessionClient } from "../session";
import { PipelineJobCard, type JobDefinition } from "./library-pipeline-job-card";
import {
  EmptyCatalogState,
  KeyValueList,
  PageSection,
  Panel,
  StatTile,
  StatusChip,
  formatBytes,
  formatDurationMs,
  formatJsonSummary,
  formatTimestamp,
} from "../ui";

const LIBRARY_ROOT_PIPELINE_SUMMARIES_QUERY = `
  query LibraryRootPipelineSummaries {
    libraryRootPipelineSummaries {
      root {
        id
        name
        path
        paths
        collectionType
        enabled
        scanJobId
      }
      ingestCounts {
        total
        discovered
        resolved
        unavailable
      }
      metadataCounts {
        pending
        complete
        failed
      }
      probeCounts {
        pending
        ready
        failed
      }
      seekArtifactCounts {
        ready
        pending
        failed
      }
    }
  }
`;

const LIBRARY_INGEST_CANDIDATES_QUERY = `
  query LibraryIngestCandidates(
    $rootId: String
    $filter: LibraryIngestCandidateFilterInput
    $page: ConnectionPageInput
  ) {
    libraryIngestCandidates(rootId: $rootId, filter: $filter, page: $page) {
      totalCount
      nodes {
        id
        libraryRootId
        ingestStatus
        metadataStatus
        discoveredAtMs
        updatedAtMs
        unavailableAtMs
        mediaSource {
          id
          ownerKind
          ownerId
          path
          relativePath
          displayName
          fileSizeBytes
          modifiedAtMs
          sourceSignatureScheme
          sourceSignatureValue
          availability
          probeStatus
          probeError
          technicalDetails {
            durationMs
            container
            videoCodec
            videoProfile
            videoLevel
            videoBitDepth
            videoRefFrames
            videoIsInterlaced
            videoRotationDegrees
            videoSampleAspectRatio
            videoDisplayAspectRatio
            videoIsAnamorphic
            videoChromaSubsampling
            width
            height
            frameRate
            bitrateBps
            audioTracks {
              streamIndex
              codec
              language
              channels
              bitrateBps
              sampleRateHz
              bitDepth
              channelLayout
              isDefault
              title
            }
            subtitleTracks {
              streamIndex
              codec
              language
              isDefault
              isForced
              isSdh
              title
              deliveryKind
            }
          }
        }
      }
    }
  }
`;

const JOBS_QUERY = `
  query LibraryJobs {
    jobs(filter: { ownerKind: FIRST_PARTY }, page: { limit: 64, offset: 0 }) {
      nodes {
        id
        displayName
        description
        enabled
        deferredUntilMs
        nextRunAtMs
        lastRunId
        lastRunState
        lastRunStartedAtMs
        lastRunFinishedAtMs
        lastRunErrorCode
        supportsCancellation
        registrationState
      }
    }
  }
`;

type LibraryRootPipelineSummary = {
  root: {
    id: string;
    name: string;
    path: string;
    paths?: string[];
    scanJobId: string;
    enabled: boolean;
    collectionType?: string | null;
  };
  ingestCounts: {
    total: number;
    discovered: number;
    resolved: number;
    unavailable: number;
  };
  metadataCounts: {
    pending: number;
    complete: number;
    failed: number;
  };
  probeCounts: {
    pending: number;
    ready: number;
    failed: number;
  };
  seekArtifactCounts: {
    ready: number;
    pending: number;
    failed: number;
  };
};

type IngestCandidate = {
  id: string;
  libraryRootId: string;
  ingestStatus: "DISCOVERED" | "RESOLVED" | "UNAVAILABLE";
  metadataStatus: "PENDING" | "COMPLETE" | "FAILED";
  discoveredAtMs: number;
  updatedAtMs: number;
  unavailableAtMs: number | null;
  mediaSource: MediaSource;
};

const PIPELINE_JOB_IDS = [
  "library.probe_pending_sources",
  "library.resolve_pending_metadata",
  "artifacts.derive_pending_subtitles",
  "artifacts.derive_pending_seek_artifacts",
] as const;

function blockedReasonsForCandidate(
  candidate: IngestCandidate | null,
  rootSummary: LibraryRootPipelineSummary | null,
): string[] {
  if (!candidate) {
    return [];
  }
  const reasons: string[] = [];
  if (candidate.mediaSource.availability === "UNAVAILABLE") {
    reasons.push("Source file is currently unavailable on disk.");
  }
  if (candidate.mediaSource.probeStatus === "PENDING") {
    reasons.push("ffprobe has not completed for this source yet.");
  }
  if (candidate.mediaSource.probeStatus === "FAILED") {
    reasons.push("ffprobe failed and Volt is holding the source out of metadata resolution.");
  }
  if (candidate.metadataStatus === "FAILED") {
    reasons.push("Metadata resolution failed and needs operator attention.");
  }
  if (
    candidate.mediaSource.probeStatus === "READY" &&
    rootSummary &&
    rootSummary.seekArtifactCounts.pending > 0
  ) {
    reasons.push("Seek artifacts are still pending for this library root.");
  }
  return reasons;
}

function candidateStatusTone(value: string): "good" | "warn" | "bad" | "accent" | "neutral" {
  switch (value) {
    case "READY":
    case "COMPLETE":
    case "RESOLVED":
    case "AVAILABLE":
      return "good";
    case "FAILED":
    case "UNAVAILABLE":
      return "bad";
    case "PENDING":
    case "DISCOVERED":
      return "warn";
    default:
      return "neutral";
  }
}

function rootSummaryTotals(summaries: LibraryRootPipelineSummary[]) {
  return summaries.reduce(
    (totals, summary) => {
      totals.sources += summary.ingestCounts.total;
      totals.discovered += summary.ingestCounts.discovered;
      totals.metadataFailures += summary.metadataCounts.failed;
      totals.probeFailures += summary.probeCounts.failed;
      totals.seekPending += summary.seekArtifactCounts.pending;
      return totals;
    },
    {
      sources: 0,
      discovered: 0,
      metadataFailures: 0,
      probeFailures: 0,
      seekPending: 0,
    },
  );
}

function ScanLibraryButton({ name, request }: {
  name: string;
  request: () => Promise<{ runJobNow: { disposition: string } }>;
}) {
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState("");
  async function startScan() {
    setPending(true);
    setMessage("");
    try {
      const { runJobNow } = await request();
      setMessage(runJobNow.disposition === "RETURNED_ACTIVE"
        ? `A scan is already active for ${name}.`
        : `Scan requested for ${name}.`);
    } catch {
      // The library page displays the mutation error.
    } finally {
      setPending(false);
    }
  }
  return (
    <div className="library-actions">
      <button className="secondary-button" type="button" disabled={pending} onClick={startScan}>
        {pending ? "Requesting scan…" : `Scan ${name}`}
      </button>
      <span className="muted-copy" role="status">{message}</span>
    </div>
  );
}

function libraryTab(type: string | null | undefined): string {
  if (!type) return "movies";
  return libraryKinds.some(([value]) => value === type) ? type : "other";
}

export function LibraryPage({ auth }: { auth: AuthSnapshot }) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const operationsVisible = canReadOperations(auth);
  const operationsManage = canManageOperations(auth);
  const libraryManage = canManageLibrary(auth);
  const [kind, setKind] = useState<string | null>(null);
  const [selectedRootId, setSelectedRootId] = useState<string | null>(null);
  const [pendingSelectedRootId, setPendingSelectedRootId] = useState<string | null>(null);
  const [selectedCandidateId, setSelectedCandidateId] = useState<string | null>(null);
  const [filterState, setFilterState] = useState({
    ingestStatus: "",
    metadataStatus: "",
    probeStatus: "",
    availability: "",
    search: "",
  });
  const [pageOffset, setPageOffset] = useState(0);
  const [addingLibrary, setAddingLibrary] = useState(false);
  const [editingLibrary, setEditingLibrary] = useState<ManagedLibrary | null>(null);
  const [deletingLibrary, setDeletingLibrary] = useState<{ id: string; name: string } | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const deferredIngestStatus = useDeferredValue(filterState.ingestStatus);
  const deferredMetadataStatus = useDeferredValue(filterState.metadataStatus);
  const deferredProbeStatus = useDeferredValue(filterState.probeStatus);
  const deferredAvailability = useDeferredValue(filterState.availability);
  const deferredSearch = useDeferredValue(filterState.search);

  const [rootSummariesResult, reexecuteRootSummaries] = useQuery<{
    libraryRootPipelineSummaries: LibraryRootPipelineSummary[];
  }>({
    query: LIBRARY_ROOT_PIPELINE_SUMMARIES_QUERY,
    requestPolicy: "network-only",
  });

  const [candidatesResult, reexecuteCandidates] = useQuery<{
    libraryIngestCandidates: {
      totalCount: number;
      nodes: IngestCandidate[];
    };
  }>({
    query: LIBRARY_INGEST_CANDIDATES_QUERY,
    variables: {
      rootId: selectedRootId,
      filter: {
        ...(deferredIngestStatus ? { ingestStatus: deferredIngestStatus } : {}),
        ...(deferredMetadataStatus ? { metadataStatus: deferredMetadataStatus } : {}),
        ...(deferredProbeStatus ? { probeStatus: deferredProbeStatus } : {}),
        ...(deferredAvailability ? { availability: deferredAvailability } : {}),
        ...(deferredSearch.trim() ? { search: deferredSearch.trim() } : {}),
      },
      page: {
        limit: 50,
        offset: pageOffset,
      },
    },
    requestPolicy: "network-only",
  });

  const [jobsResult, reexecuteJobs] = useQuery<{ jobs: { nodes: JobDefinition[] } }>({
    query: JOBS_QUERY,
    pause: !operationsVisible,
    requestPolicy: "network-only",
  });

  useHandleGraphqlError(rootSummariesResult.error, candidatesResult.error, jobsResult.error);
  useReexecuteOnInvalidation(["library"], reexecuteRootSummaries);
  useReexecuteOnInvalidation(["library"], reexecuteCandidates);
  useReexecuteOnInvalidation(["jobs"], reexecuteJobs, !operationsVisible);

  const summaries = rootSummariesResult.data?.libraryRootPipelineSummaries ?? [];
  const visibleRoot = summaries.find(item => item.root.id === selectedRootId) ?? summaries[0];
  const currentKind = kind ?? (visibleRoot ? libraryTab(visibleRoot.root.collectionType) : "movies");
  const currentFolders = summaries.filter(item => libraryTab(item.root.collectionType) === currentKind);
  const candidates = candidatesResult.data?.libraryIngestCandidates.nodes ?? [];
  const totalCandidates = candidatesResult.data?.libraryIngestCandidates.totalCount ?? 0;
  const jobs = jobsResult.data?.jobs.nodes ?? [];

  useEffect(() => {
    if (pendingSelectedRootId) {
      if (summaries.some((summary) => summary.root.id === pendingSelectedRootId)) {
        setSelectedRootId(pendingSelectedRootId);
        setPendingSelectedRootId(null);
      }
      return;
    }
    if (!kind && !selectedRootId && summaries.length > 0) {
      setSelectedRootId(summaries[0]?.root.id ?? null);
      return;
    }
    if (
      selectedRootId && rootSummariesResult.data &&
      !summaries.some((summary) => summary.root.id === selectedRootId)
    ) {
      setSelectedRootId(summaries.find(({ root }) => !kind || libraryTab(root.collectionType) === kind)?.root.id ?? null);
    }
  }, [pendingSelectedRootId, selectedRootId, summaries, kind, rootSummariesResult.data]);

  useEffect(() => {
    setPageOffset(0);
  }, [
    deferredAvailability,
    deferredIngestStatus,
    deferredMetadataStatus,
    deferredProbeStatus,
    deferredSearch,
    selectedRootId,
  ]);

  useEffect(() => {
    if (!selectedCandidateId && candidates.length > 0) {
      setSelectedCandidateId(candidates[0]?.id ?? null);
      return;
    }
    if (
      selectedCandidateId &&
      candidates.length > 0 &&
      !candidates.some((candidate) => candidate.id === selectedCandidateId)
    ) {
      setSelectedCandidateId(candidates[0]?.id ?? null);
    }
  }, [candidates, selectedCandidateId]);

  const selectedRootSummary =
    summaries.find((summary) => summary.root.id === selectedRootId) ?? null;
  const selectedCandidate =
    candidates.find((candidate) => candidate.id === selectedCandidateId) ?? null;
  const musicRoot = selectedRootSummary?.root.collectionType === "music" ? selectedRootSummary.root : null;
  const [musicResult, reloadMusic] = useQuery<{ libraryMusicTracks: Array<{ id: string; title: string; artist: string; album: string; format: string }> }>({
    query: `query LibraryMusicTracks($rootId: String!) { libraryMusicTracks(rootId: $rootId) { id title artist album format } }`,
    variables: { rootId: musicRoot?.id ?? "" },
    pause: !musicRoot,
    requestPolicy: "network-only",
  });
  const useAlbumCatalog = Boolean(musicRoot && musicResult.error?.graphQLErrors.some(
    error => /(?:unknown field|cannot query field) ["']libraryMusicTracks["']/i.test(error.message),
  ));
  const [albumResult, reloadAlbums] = useQuery<{
    musicAlbums: Array<{ title: string; tracks: Array<{ id: string; title: string; artist: string; format: string }> }>;
  }>({
    query: `query AdminMusicAlbumCatalog { musicAlbums { title tracks { id title artist format } } }`,
    pause: !useAlbumCatalog,
    requestPolicy: "network-only",
  });
  useReexecuteOnInvalidation(["jobs", "library"], reloadMusic, !musicRoot || useAlbumCatalog);
  useReexecuteOnInvalidation(["jobs", "library"], reloadAlbums, !useAlbumCatalog);
  const tracks = useAlbumCatalog
    ? albumResult.data?.musicAlbums.flatMap(album => album.tracks.map(track => ({ ...track, album: album.title })))
    : musicResult.data?.libraryMusicTracks;
  const trackError = useAlbumCatalog ? albumResult.error : musicResult.error;
  const folderCountKnown = !useAlbumCatalog || (musicRoot?.enabled &&
    summaries.filter(({ root }) => root.enabled && root.collectionType === "music").length === 1);
  const aggregateTotals = rootSummaryTotals(summaries);
  const displayedJobIds = useMemo(() => {
    const ids: string[] = [...PIPELINE_JOB_IDS];
    if (selectedRootSummary?.root.scanJobId) {
      ids.push(selectedRootSummary.root.scanJobId);
    }
    return ids;
  }, [selectedRootSummary?.root.scanJobId]);
  const displayedJobs = jobs.filter((job) => displayedJobIds.includes(job.id));

  useJobEvents(displayedJobIds, operationsVisible);

  const runMutation = async <TData, TVariables extends AnyVariables>(
    query: string,
    variables: TVariables,
    domains: DataDomain[],
  ): Promise<TData> => {
    setLocalError(null);
    try {
      const data = await expectGraphqlResult<TData, TVariables>(
        client.mutation(query, variables).toPromise(),
      );
      invalidate(domains);
      return data;
    } catch (error) {
      const message = graphqlErrorMessage(error as Error);
      setLocalError(message);
      throw error;
    }
  };

  return (
    <PageSection
      title="Library setup"
      description="Add folders, check scans and review unmatched files."
      actions={libraryManage && <button id="add-library-button" className="primary-button" type="button" onClick={() => setAddingLibrary(true)}>+ Add library</button>}
    >
      {localError ? <div className="error-card" role="alert">{localError}</div> : null}
      {rootSummariesResult.error && <div className="error-card">
        <p role="alert">{rootSummariesResult.error.message}</p>
        <button className="secondary-button" type="button" onClick={() => reexecuteRootSummaries({ requestPolicy: "network-only" })}>Retry loading libraries</button>
      </div>}
      {[candidatesResult.error, jobsResult.error].filter(Boolean).map((error, index) => <div className="error-card" role="alert" key={index}>{error!.message}</div>)}

      {libraryManage && (addingLibrary || editingLibrary) && <AddLibraryDialog initialType={currentKind}
        initialDraft={editingLibrary ?? undefined} accessToken={auth.access_token} onClose={() => {
          setAddingLibrary(false);
          setEditingLibrary(null);
        }} onAdd={async (draft) => {
          const library = editingLibrary
            ? await updateManagedLibrary(auth.access_token, editingLibrary.id, draft)
            : await createManagedLibrary(auth.access_token, draft);
          setKind(libraryTab(library.collectionType));
          setPendingSelectedRootId(library.id);
          setSelectedCandidateId(null);
          invalidate(["library", "jobs", "audit"]);
        }} />}
      {libraryManage && deletingLibrary && <DeleteLibraryDialog name={deletingLibrary.name}
        onClose={() => setDeletingLibrary(null)} onDelete={async () => {
          await deleteManagedLibrary(auth.access_token, deletingLibrary.id);
          if (selectedRootId === deletingLibrary.id) {
            setKind(currentKind);
            setSelectedRootId(currentFolders.find(({ root }) => root.id !== deletingLibrary.id)?.root.id ?? null);
            setSelectedCandidateId(null);
          }
          if (pendingSelectedRootId === deletingLibrary.id) setPendingSelectedRootId(null);
          invalidate(["library", "jobs", "audit"]);
          requestAnimationFrame(() => document.getElementById("add-library-button")?.focus());
        }} />}

      {rootSummariesResult.fetching && !rootSummariesResult.data ? <AdminSkeleton label="Loading library status…" /> : <div className="summary-strip summary-strip--library">
        <StatTile label="Libraries" value={summaries.length} />
        <StatTile label="Video files" value={aggregateTotals.sources} />
        <StatTile label="Waiting to match" value={aggregateTotals.discovered} />
        <StatTile label="Metadata errors" value={aggregateTotals.metadataFailures} />
        <StatTile label="File check errors" value={aggregateTotals.probeFailures} />
        <StatTile label="Preparing seeking" value={aggregateTotals.seekPending} />
      </div>}

      <div className="library-type-tabs" role="group" aria-label="Library types">
        {libraryKinds.map(([type,label]) => <button type="button" key={type} aria-pressed={currentKind === type} onClick={() => {
          const first = summaries.find(item => libraryTab(item.root.collectionType) === type);
          setKind(type); setPendingSelectedRootId(null); setSelectedRootId(first?.root.id ?? null); setSelectedCandidateId(null);
        }}>{label}</button>)}
      </div>
      {!currentFolders.length && summaries.length > 0 ? <Panel title={libraryKinds.find(([type])=>type===currentKind)?.[1] ?? "Folders"}>
        <p>No folder is configured for this section.</p>{libraryManage && <button type="button" className="secondary-button" onClick={()=>setAddingLibrary(true)}>Add library</button>}
      </Panel> : <div className="library-studio">
        <aside className="library-studio__rail">
          <Panel title="Libraries">
            {!rootSummariesResult.data && (rootSummariesResult.fetching || rootSummariesResult.error) ? null : summaries.length === 0 ? (
              <EmptyCatalogState
                title="No libraries yet"
                body="Add a folder to find its media and download title details."
              />
            ) : (
              <div className="root-card-list">
                {currentFolders.map((summary) => {
                  const { id, name, path, collectionType } = summary.root;
                  const paths = summary.root.paths?.length ? summary.root.paths : [path];
                  return (
                    <div className="library-root-entry" key={summary.root.id}>
                      <button
                        className={`root-card ${selectedRootId === summary.root.id ? "is-selected" : ""}`}
                        aria-pressed={selectedRootId === summary.root.id}
                        onClick={() => setSelectedRootId(summary.root.id)}
                        type="button"
                      >
                        <div className="root-card__header">
                          <div>
                            <strong>{summary.root.name}</strong>
                            {paths.map(path => <span key={path}>{path}</span>)}
                          </div>
                          <StatusChip tone={summary.metadataCounts.failed > 0 ? "bad" : "good"}>
                            {summary.root.collectionType === "music" ? (summary.root.id === musicRoot?.id && tracks && folderCountKnown ? `${tracks.length} tracks` : "Music") : summary.root.collectionType === "games" ? "Games" : `${summary.ingestCounts.total} files`}
                          </StatusChip>
                        </div>
                        {summary.root.collectionType !== "music" && <div className="root-card__metrics">
                          <StatusChip tone="warn">
                            File checks · {summary.probeCounts.pending}
                          </StatusChip>
                          <StatusChip tone={summary.metadataCounts.failed > 0 ? "bad" : "neutral"}>
                            Metadata errors · {summary.metadataCounts.failed}
                          </StatusChip>
                          <StatusChip tone={summary.seekArtifactCounts.pending > 0 ? "warn" : "neutral"}>
                            Seeking · {summary.seekArtifactCounts.pending}
                          </StatusChip>
                        </div>}
                      </button>
                      {libraryManage && <div className="library-root-controls">
                        <button type="button" className="secondary-button" aria-label={`Edit ${name}`}
                          onClick={() => setEditingLibrary({ id, name, collectionType: collectionType ?? null, paths })}>Edit</button>
                        <button type="button" className="secondary-button secondary-button--danger"
                          aria-label={`Delete ${summary.root.name}`} onClick={() => setDeletingLibrary(summary.root)}>Delete</button>
                      </div>}
                    </div>
                  );
                })}
              </div>
            )}
          </Panel>

          {selectedRootSummary && <div className="expected-naming">
            <span>Expected naming</span><code>{({
              movies:"Movies / Title (Year) / Title (Year).mkv",
              tvshows:"TV / Series / Season 01 / Series S01E01.mkv",
              anime:"Anime / Series / Season 01 / Series S01E01.mkv",
              music:"Music / Artist / Album / 01 - Track.flac",
              other:"Videos / Title.mp4", youtube:"YouTube / Video title.mp4"
            } as Record<string,string>)[currentKind] ?? "Title.ext"}</code>
          </div>}
          <details className="pipeline-disclosure"><summary>Background tasks</summary>
          <Panel title="Scheduled tasks">
            {!operationsVisible ? (
              <div className="permission-note">
                <p>Job controls require operations visibility on this account.</p>
                <p>You can still inspect roots, queue state, and media source details.</p>
              </div>
            ) : jobsResult.fetching && !jobsResult.data ? <AdminSkeleton label="Loading background tasks…" /> : jobsResult.error && !jobsResult.data ? null : displayedJobs.length === 0 ? (
              <EmptyCatalogState
                title="No pipeline jobs"
                body="Volt has not surfaced any of the ingest pipeline jobs for this selection yet."
              />
            ) : (
              <div className="pipeline-card-list">
                {displayedJobs.map((job) => (
                  <PipelineJobCard
                    key={job.id}
                    job={job}
                    canManage={operationsManage}
                    onMutate={runMutation}
                  />
                ))}
              </div>
            )}
          </Panel>
          </details>
        </aside>

        {selectedRootSummary && <aside className="library-attention"><Panel title="Needs attention">
          {([
            ["Waiting to match", selectedRootSummary.ingestCounts.discovered, "ingestStatus", "DISCOVERED"],
            ["Metadata errors", selectedRootSummary.metadataCounts.failed, "metadataStatus", "FAILED"],
            ["File check errors", selectedRootSummary.probeCounts.failed, "probeStatus", "FAILED"],
          ] as const).map(([label,count,key,value])=><div key={key}><span>{label}</span><strong>{count}</strong>{count>0 && <button type="button" className="text-button" onClick={()=>{
            setFilterState({ingestStatus:"",metadataStatus:"",probeStatus:"",availability:"",search:"",[key]:value});
            document.getElementById("library-media-files")?.focus();
          }}>Review</button>}</div>)}
        </Panel></aside>}
        <section className="library-studio__queue" id="library-media-files" tabIndex={-1}>
          {operationsManage && selectedRootSummary?.root.enabled && (
            <ScanLibraryButton
              key={selectedRootSummary.root.id}
              name={selectedRootSummary.root.name}
              request={() => runMutation(
                `mutation ScanSelectedLibrary($id: String!) { runJobNow(id: $id) { disposition } }`,
                { id: selectedRootSummary.root.scanJobId },
                ["jobs", "audit", "library"],
              )}
            />
          )}
          {selectedRootSummary && (selectedRootSummary.root.collectionType === "youtube" || selectedRootSummary.root.collectionType === "other") && <OtherLibraryVideos key={selectedRootSummary.root.id} rootId={selectedRootSummary.root.id} />}
          {musicRoot ? <Panel title={useAlbumCatalog ? "Player music catalog" : "Music tracks"}>
            {useAlbumCatalog && !folderCountKnown && <p>Showing tracks from all music libraries available to this account.</p>}
            {trackError ? <p role="alert">{trackError.message}</p>
              : !tracks ? <AdminSkeleton label="Loading tracks…" />
              : tracks.length === 0 ? <p>{useAlbumCatalog ? "No tracks are available to this account." : "No audio files found in this folder."}</p>
              : <ul className="detail-list">{tracks.map(track => <li key={track.id}><strong>{track.title}</strong> · {track.artist} · {track.album} · {track.format}</li>)}</ul>}
          </Panel> : <Panel title="Media files">
            <div className="filter-row filter-row--library">
              <input
                aria-label="Search ingest queue"
                placeholder="Search file name or relative path"
                value={filterState.search}
                onChange={(event) =>
                  setFilterState((current) => ({ ...current, search: event.target.value }))
                }
              />
              <select
                aria-label="Ingest state"
                value={filterState.ingestStatus}
                onChange={(event) =>
                  setFilterState((current) => ({ ...current, ingestStatus: event.target.value }))
                }
              >
                <option value="">All scan results</option>
                <option value="DISCOVERED">Found</option>
                <option value="RESOLVED">Matched</option>
                <option value="UNAVAILABLE">Unavailable</option>
              </select>
              <select
                aria-label="Metadata state"
                value={filterState.metadataStatus}
                onChange={(event) =>
                  setFilterState((current) => ({ ...current, metadataStatus: event.target.value }))
                }
              >
                <option value="">All metadata results</option>
                <option value="PENDING">Pending</option>
                <option value="COMPLETE">Complete</option>
                <option value="FAILED">Failed</option>
              </select>
              <select
                aria-label="Probe state"
                value={filterState.probeStatus}
                onChange={(event) =>
                  setFilterState((current) => ({ ...current, probeStatus: event.target.value }))
                }
              >
                <option value="">All file checks</option>
                <option value="PENDING">Pending</option>
                <option value="READY">Ready</option>
                <option value="FAILED">Failed</option>
              </select>
              <select
                aria-label="Source availability"
                value={filterState.availability}
                onChange={(event) =>
                  setFilterState((current) => ({ ...current, availability: event.target.value }))
                }
              >
                <option value="">All availability</option>
                <option value="AVAILABLE">Available</option>
                <option value="UNAVAILABLE">Unavailable</option>
              </select>
              <StatusChip tone="neutral">
                {candidates.length ? pageOffset + 1 : 0}-{Math.min(pageOffset + candidates.length, totalCandidates)} of{" "}
                {totalCandidates}
              </StatusChip>
            </div>

            {candidatesResult.fetching && !candidatesResult.data ? <AdminSkeleton label="Loading media sources…" /> : candidatesResult.error && !candidatesResult.data ? null : candidates.length === 0 ? (
              <EmptyCatalogState
                title="No matching files"
                body="Try another filter or select a different library."
              />
            ) : (
              <>
                <div className="table-shell">
                  <table className="responsive-table" role="table">
                    <thead role="rowgroup">
                      <tr role="row">
                        <th role="columnheader" scope="col">File</th>
                        <th role="columnheader" scope="col">Library</th>
                        <th role="columnheader" scope="col">Availability</th>
                        <th role="columnheader" scope="col">Scan</th>
                        <th role="columnheader" scope="col">Metadata</th>
                        <th role="columnheader" scope="col">File check</th>
                        <th role="columnheader" scope="col">Owner</th>
                        <th role="columnheader" scope="col">Updated</th>
                      </tr>
                    </thead>
                    <tbody role="rowgroup">
                      {candidates.map((candidate) => (
                        <tr role="row"
                          key={candidate.id}
                          className={selectedCandidateId === candidate.id ? "selected-row" : undefined}
                          onClick={() => setSelectedCandidateId(candidate.id)}
                        >
                          <td role="cell" data-label="File">
                            <div className="table-stack">
                              <button className="table-select-button" type="button" aria-pressed={selectedCandidateId === candidate.id} onClick={() => setSelectedCandidateId(candidate.id)}>{candidate.mediaSource.displayName}</button>
                              <span>{candidate.mediaSource.relativePath}</span>
                            </div>
                          </td>
                          <td role="cell" data-label="Library">
                            {summaries.find((summary) => summary.root.id === candidate.libraryRootId)?.root
                              .name ?? candidate.libraryRootId}
                          </td>
                          <td role="cell" data-label="Availability">
                            <StatusChip tone={candidateStatusTone(candidate.mediaSource.availability)}>
                              {candidate.mediaSource.availability.toLowerCase()}
                            </StatusChip>
                          </td>
                          <td role="cell" data-label="Scan">
                            <StatusChip tone={candidateStatusTone(candidate.ingestStatus)}>
                              {candidate.ingestStatus.toLowerCase()}
                            </StatusChip>
                          </td>
                          <td role="cell" data-label="Metadata">
                            <StatusChip tone={candidateStatusTone(candidate.metadataStatus)}>
                              {candidate.metadataStatus.toLowerCase()}
                            </StatusChip>
                          </td>
                          <td role="cell" data-label="File check">
                            <StatusChip tone={candidateStatusTone(candidate.mediaSource.probeStatus)}>
                              {candidate.mediaSource.probeStatus.toLowerCase()}
                            </StatusChip>
                          </td>
                          <td role="cell" data-label="Owner">
                            {candidate.mediaSource.ownerKind && candidate.mediaSource.ownerId
                              ? `${candidate.mediaSource.ownerKind.toLowerCase()} · ${candidate.mediaSource.ownerId}`
                              : "Unresolved"}
                          </td>
                          <td role="cell" data-label="Updated">{formatTimestamp(candidate.updatedAtMs)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>

                <div className="pagination-row">
                  <button
                    className="secondary-button"
                    disabled={pageOffset === 0}
                    onClick={() => setPageOffset((current) => Math.max(0, current - 50))}
                    type="button"
                  >
                    Previous
                  </button>
                  <button
                    className="secondary-button"
                    disabled={pageOffset + 50 >= totalCandidates}
                    onClick={() => setPageOffset((current) => current + 50)}
                    type="button"
                  >
                    Next
                  </button>
                </div>
              </>
            )}
          </Panel>}
        </section>

        {!musicRoot && <aside className="library-studio__inspector">
          <Panel title="Inspector">
            {!selectedCandidate ? (
              <EmptyCatalogState
                title="Choose a media source"
                body="Select a queue entry to inspect the file, technical details, and current pipeline blockers."
              />
            ) : (
              <div className="stack">
                <div className="inspector-header">
                  <div>
                    <strong>{selectedCandidate.mediaSource.displayName}</strong>
                    <span>{selectedCandidate.mediaSource.relativePath}</span>
                  </div>
                  <StatusChip tone={candidateStatusTone(selectedCandidate.metadataStatus)}>
                    {selectedCandidate.metadataStatus.toLowerCase()}
                  </StatusChip>
                </div>

                <KeyValueList
                  items={[
                    { label: "Full path", value: selectedCandidate.mediaSource.path },
                    { label: "Relative path", value: selectedCandidate.mediaSource.relativePath },
                    {
                      label: "File size",
                      value: formatBytes(selectedCandidate.mediaSource.fileSizeBytes),
                    },
                    {
                      label: "Modified",
                      value: formatTimestamp(selectedCandidate.mediaSource.modifiedAtMs),
                    },
                    {
                      label: "Source signature",
                      value: `${selectedCandidate.mediaSource.sourceSignatureScheme}:${selectedCandidate.mediaSource.sourceSignatureValue}`,
                    },
                    {
                      label: "Availability",
                      value: selectedCandidate.mediaSource.availability.toLowerCase(),
                    },
                    {
                      label: "Probe error",
                      value: selectedCandidate.mediaSource.probeError ?? "No probe error",
                    },
                  ]}
                />

                <Panel title="Blocked by">
                  {blockedReasonsForCandidate(selectedCandidate, selectedRootSummary).length === 0 ? (
                    <p className="muted-copy">
                      This source is not currently blocked by probe or metadata state.
                    </p>
                  ) : (
                    <ul className="detail-list">
                      {blockedReasonsForCandidate(selectedCandidate, selectedRootSummary).map(
                        (reason) => (
                          <li key={reason}>{reason}</li>
                        ),
                      )}
                    </ul>
                  )}
                </Panel>

                <Panel title="Technical details">
                  {selectedCandidate.mediaSource.technicalDetails ? (
                    <div className="stack technical-metadata">
                      <KeyValueList
                        items={[
                          {
                            label: "Duration",
                            value: formatDurationMs(
                              selectedCandidate.mediaSource.technicalDetails.durationMs,
                            ),
                          },
                          {
                            label: "Container",
                            value:
                              selectedCandidate.mediaSource.technicalDetails.container ?? "Unknown",
                          },
                          {
                            label: "Video",
                            value: [
                              selectedCandidate.mediaSource.technicalDetails.videoCodec,
                              selectedCandidate.mediaSource.technicalDetails.videoProfile,
                              selectedCandidate.mediaSource.technicalDetails.videoLevel,
                            ]
                              .filter(Boolean)
                              .join(" · ") || "No video track",
                          },
                          {
                            label: "Bit depth / chroma",
                            value: [
                              selectedCandidate.mediaSource.technicalDetails.videoBitDepth != null
                                ? `${selectedCandidate.mediaSource.technicalDetails.videoBitDepth}-bit`
                                : null,
                              selectedCandidate.mediaSource.technicalDetails.videoChromaSubsampling,
                            ]
                              .filter(Boolean)
                              .join(" · ") || "Unknown",
                          },
                          {
                            label: "Raster",
                            value:
                              selectedCandidate.mediaSource.technicalDetails.width &&
                              selectedCandidate.mediaSource.technicalDetails.height
                                ? `${selectedCandidate.mediaSource.technicalDetails.width}×${selectedCandidate.mediaSource.technicalDetails.height}`
                                : "Unknown",
                          },
                          {
                            label: "Frame rate / bitrate",
                            value: [
                              selectedCandidate.mediaSource.technicalDetails.frameRate != null
                                ? `${selectedCandidate.mediaSource.technicalDetails.frameRate.toFixed(3)} fps`
                                : null,
                              selectedCandidate.mediaSource.technicalDetails.bitrateBps != null
                                ? `${(selectedCandidate.mediaSource.technicalDetails.bitrateBps / 1_000_000).toFixed(2)} Mbps`
                                : null,
                            ]
                              .filter(Boolean)
                              .join(" · ") || "Unknown",
                          },
                        ]}
                      />

                      <div>
                        <h4>Audio tracks</h4>
                        {selectedCandidate.mediaSource.technicalDetails.audioTracks.length === 0 ? (
                          <p className="muted-copy">No audio track metadata available.</p>
                        ) : (
                          <ul className="detail-list">
                            {selectedCandidate.mediaSource.technicalDetails.audioTracks.map((track) => (
                              <li key={`audio-${track.streamIndex}`}>
                                #{track.streamIndex} · {track.codec ?? "unknown codec"} ·{" "}
                                {track.language ?? "und"} ·{" "}
                                {track.channels != null ? `${track.channels} ch` : "channel count unknown"}
                                {track.title ? ` · ${track.title}` : ""}
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>

                      <div>
                        <h4>Subtitle tracks</h4>
                        {selectedCandidate.mediaSource.technicalDetails.subtitleTracks.length === 0 ? (
                          <p className="muted-copy">No subtitle track metadata available.</p>
                        ) : (
                          <ul className="detail-list">
                            {selectedCandidate.mediaSource.technicalDetails.subtitleTracks.map(
                              (track) => (
                                <li key={`subtitle-${track.streamIndex}`}>
                                  #{track.streamIndex} · {track.codec ?? "unknown codec"} ·{" "}
                                  {track.language ?? "und"} · {track.deliveryKind.toLowerCase()}
                                  {track.isForced ? " · forced" : ""}
                                  {track.isSdh ? " · SDH" : ""}
                                  {track.title ? ` · ${track.title}` : ""}
                                </li>
                              ),
                            )}
                          </ul>
                        )}
                      </div>
                    </div>
                  ) : (
                    <p className="muted-copy">
                      Volt does not have technical media details for this source yet.
                    </p>
                  )}
                </Panel>

                <details className="raw-disclosure">
                  <summary>Raw source payload</summary>
                  <pre>{formatJsonSummary(selectedCandidate)}</pre>
                </details>
              </div>
            )}
          </Panel>
        </aside>}
      </div>}
    </PageSection>
  );
}
