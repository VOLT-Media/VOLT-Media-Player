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
import { MediaToolsNotice } from "../media-tools";
import { canManageLibrary, canManageOperations, canReadOperations } from "../permissions";
import { useHandleGraphqlError, useSessionClient } from "../session";
import {
  EmptyCatalogState,
  KeyValueList,
  PageSection,
  Panel,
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

function blockedReasonsForCandidate(
  candidate: IngestCandidate | null,
  rootSummary: LibraryRootPipelineSummary | null,
): string[] {
  if (!candidate) {
    return [];
  }
  const reasons: string[] = [];
  if (candidate.mediaSource.availability === "UNAVAILABLE") {
    reasons.push("The file is missing from the disk.");
  }
  if (candidate.mediaSource.probeStatus === "PENDING") {
    reasons.push("This file hasn’t been checked yet.");
  }
  if (candidate.mediaSource.probeStatus === "FAILED") {
    reasons.push("VOLT couldn’t read this file, so it isn’t shown in the player. It may be damaged or incomplete.");
  }
  if (candidate.metadataStatus === "FAILED") {
    reasons.push("No matching title was found. Check the file name.");
  }
  if (
    candidate.mediaSource.probeStatus === "READY" &&
    rootSummary &&
    rootSummary.seekArtifactCounts.pending > 0
  ) {
    reasons.push("Preview pictures for this library are still being made.");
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
  return <>
    <button className="secondary-button" type="button" disabled={pending} aria-label={`Scan ${name}`} onClick={startScan}>
      {pending ? "Starting…" : "Scan"}
    </button>
    <span className="library-card__message" role="status">{message}</span>
  </>;
}

const LIBRARY_NAMING: Record<string, string> = {
  movies: "Movies / Title (Year) / Title (Year).mkv",
  tvshows: "TV / Series / Season 01 / Series S01E01.mkv",
  anime: "Anime / Series / Season 01 / Series S01E01.mkv",
  music: "Music / Artist / Album / 01 - Track.flac",
  books: "Books / Author / Title / Title.epub, or the recordings of an audiobook",
  youtube: "YouTube / Video title.mp4",
};

/** Files that will not play or be listed properly until somebody looks at them. */
function problemCount({ metadataCounts, probeCounts, ingestCounts }: LibraryRootPipelineSummary): number {
  return metadataCounts.failed + probeCounts.failed + (ingestCounts.unavailable ?? 0);
}

const MATCH_PROGRESS_INTERVAL_MS = 5000;

/** Music and books are listed from their own files; nothing is matched online. */
const listedFromFiles = (type: string | null | undefined) => type === "music" || type === "books";

/** How far matching has come, or null when no file is waiting for its title. */
function matchProgress({ root, ingestCounts, metadataCounts, probeCounts }: LibraryRootPipelineSummary) {
  if (!root.enabled || listedFromFiles(root.collectionType)) return null;
  // Files that couldn’t be read or matched stay “discovered”, but nothing more happens to them.
  const waiting = ingestCounts.discovered - metadataCounts.failed - probeCounts.failed;
  if (waiting <= 0) return null;
  const total = ingestCounts.total - (ingestCounts.unavailable ?? 0);
  return { done: total - waiting, total };
}

function librarySummary(summary: LibraryRootPipelineSummary): string {
  const { total } = summary.ingestCounts;
  if (summary.root.collectionType === "music") return "Music library";
  if (summary.root.collectionType === "books") return "Books and audiobooks";
  if (!total) return "Nothing found yet";
  return `${total.toLocaleString()} ${total === 1 ? "file" : "files"}`;
}

const BOOK_FORMATS = { AUDIO: "Audiobook", EPUB: "EPUB", PDF: "PDF", COMIC: "Comic" } as const;

function LibraryBooks({ rootId }: { rootId: string }) {
  const [result, reload] = useQuery<{ libraryBooks: Array<{ id: string; title: string; author: string; format: keyof typeof BOOK_FORMATS; files: number }> }>({
    query: `query LibraryBooks($rootId: String!) { libraryBooks(rootId: $rootId) { id title author format files } }`,
    variables: { rootId },
    requestPolicy: "network-only",
  });
  useReexecuteOnInvalidation(["jobs", "library"], reload);
  const books = result.data?.libraryBooks;
  return <Panel title="Books and audiobooks">
    {result.error ? <p role="alert">{result.error.message}</p>
      : !books ? <AdminSkeleton label="Loading books…" />
      : books.length === 0 ? <><p>No books found in this folder. VOLT reads EPUB, PDF and CBZ files, and audiobooks as M4B, MP3 and other audio files.</p>
        <div className="expected-naming"><span>Name folders like this</span><code>{LIBRARY_NAMING.books}</code></div></>
      : <ul className="detail-list">{books.map(book => <li key={book.id}><strong>{book.title}</strong>{book.author && ` · ${book.author}`} · {BOOK_FORMATS[book.format]}{book.files > 1 && `, ${book.files} files`}</li>)}</ul>}
  </Panel>;
}

function MatchProgress({ name, done, total }: { name: string; done: number; total: number }) {
  return <div className="library-card__progress">
    <span>Matching titles · {done.toLocaleString()} of {total.toLocaleString()}</span>
    <progress max={total} value={done} aria-label={`Matching titles in ${name}`} />
  </div>;
}

function libraryTab(type: string | null | undefined): string {
  if (!type) return "movies";
  return libraryKinds.some(([value]) => value === type) ? type : "other";
}

export function LibraryPage({ auth, startAdding = false }: { auth: AuthSnapshot; startAdding?: boolean }) {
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
  const [addingLibrary, setAddingLibrary] = useState(startAdding);
  const [filesOpen, setFilesOpen] = useState(false);
  const [scanAll, setScanAll] = useState<{ busy: boolean; message: string }>({ busy: false, message: "" });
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

  useHandleGraphqlError(rootSummariesResult.error, candidatesResult.error);
  useReexecuteOnInvalidation(["library"], reexecuteRootSummaries);
  useReexecuteOnInvalidation(["library"], reexecuteCandidates);

  const summaries = rootSummariesResult.data?.libraryRootPipelineSummaries ?? [];
  const matching = summaries.some(summary => matchProgress(summary));
  useEffect(() => {
    if (!matching) return;
    // Keeps the count moving even when live updates can’t reach this browser.
    const timer = window.setInterval(
      () => reexecuteRootSummaries({ requestPolicy: "network-only" }), MATCH_PROGRESS_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [matching, reexecuteRootSummaries]);
  const visibleRoot = summaries.find(item => item.root.id === selectedRootId) ?? summaries[0];
  const currentKind = kind ?? (visibleRoot ? libraryTab(visibleRoot.root.collectionType) : "movies");
  const currentFolders = summaries.filter(item => libraryTab(item.root.collectionType) === currentKind);
  const candidates = candidatesResult.data?.libraryIngestCandidates.nodes ?? [];
  const totalCandidates = candidatesResult.data?.libraryIngestCandidates.totalCount ?? 0;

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
  const scanJobIds = useMemo(() => summaries.map(({ root }) => root.scanJobId).filter(Boolean), [summaries]);

  useJobEvents(scanJobIds, operationsVisible);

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

  const scan = (root: LibraryRootPipelineSummary["root"]) => runMutation<{ runJobNow: { disposition: string } }, { id: string }>(
    `mutation ScanSelectedLibrary($id: String!) { runJobNow(id: $id) { disposition } }`,
    { id: root.scanJobId },
    ["jobs", "audit", "library"],
  );
  const scanEverything = async () => {
    setScanAll({ busy: true, message: "" });
    try {
      for (const { root } of summaries) if (root.enabled) await scan(root);
      setScanAll({ busy: false, message: "Scanning every library. New files appear as they’re found." });
    } catch {
      setScanAll({ busy: false, message: "" });
    }
  };

  return (
    <PageSection
      title="Libraries"
      description="The folders VOLT looks in for films, shows, music, books and videos."
      actions={libraryManage && <div className="row-actions">
        {operationsManage && summaries.length > 1 && <button className="secondary-button" type="button" disabled={scanAll.busy} onClick={() => void scanEverything()}>{scanAll.busy ? "Starting…" : "Scan all"}</button>}
        <button id="add-library-button" className="primary-button" type="button" onClick={() => setAddingLibrary(true)}>+ Add library</button>
      </div>}
    >
      {canReadOperations(auth) && <MediaToolsNotice />}
      {localError ? <div className="error-card" role="alert">{localError}</div> : null}
      {scanAll.message && <div className="notice-card" role="status">{scanAll.message}</div>}
      {rootSummariesResult.error && <div className="error-card">
        <p role="alert">{rootSummariesResult.error.message}</p>
        <button className="secondary-button" type="button" onClick={() => reexecuteRootSummaries({ requestPolicy: "network-only" })}>Retry loading libraries</button>
      </div>}
      {[candidatesResult.error].filter(Boolean).map((error, index) => <div className="error-card" role="alert" key={index}>{error!.message}</div>)}

      {libraryManage && (addingLibrary || editingLibrary) && <AddLibraryDialog initialType={startAdding || !summaries.length ? "movies" : currentKind}
        initialDraft={editingLibrary ?? undefined} takenNames={summaries.map(({ root }) => root.name)} accessToken={auth.access_token} onClose={() => {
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

      {rootSummariesResult.fetching && !rootSummariesResult.data ? <AdminSkeleton label="Loading library status…" />
        : rootSummariesResult.data && summaries.length === 0 ? <div className="library-empty">
          <EmptyCatalogState title="Add your first library" body="Pick a folder on this server and say what’s in it. VOLT finds the files and adds titles and artwork for you." />
          {libraryManage && <button className="primary-button" type="button" onClick={() => setAddingLibrary(true)}>Choose a folder</button>}
        </div>
        : <ul className="library-cards" aria-label="Libraries">{summaries.map(summary => {
          const { id, name, path, collectionType } = summary.root;
          const paths = summary.root.paths?.length ? summary.root.paths : [path];
          const problems = problemCount(summary);
          const progress = matchProgress(summary);
          const kindName = libraryKinds.find(([type]) => type === libraryTab(collectionType))?.[1] ?? "Other";
          return <li key={id} className="library-card" data-selected={selectedRootId === id}>
            <button type="button" className="library-card__open" aria-pressed={selectedRootId === id} aria-label={`Show ${name}`} onClick={() => {
              setKind(libraryTab(collectionType));
              setPendingSelectedRootId(null);
              setSelectedRootId(id);
              setSelectedCandidateId(null);
            }}>
              <span className="library-card__kind">{kindName}{summary.root.enabled ? "" : " · Turned off"}</span>
              <strong>{name}</strong>
              <span>{librarySummary(summary)}</span>
              {paths.map(folder => <code key={folder}>{folder}</code>)}
              {problems > 0 && <StatusChip tone="warn">{problems} need{problems === 1 ? "s" : ""} attention</StatusChip>}
            </button>
            {progress && <MatchProgress name={name} {...progress} />}
            <div className="library-card__actions">
              {operationsManage && summary.root.enabled && <ScanLibraryButton name={name} request={() => scan(summary.root)} />}
              {libraryManage && <>
                <button type="button" className="text-button" aria-label={`Edit ${name}`}
                  onClick={() => setEditingLibrary({ id, name, collectionType: collectionType ?? null, paths })}>Edit</button>
                <button type="button" className="text-button library-card__delete" aria-label={`Delete ${name}`}
                  onClick={() => setDeletingLibrary(summary.root)}>Delete</button>
              </>}
            </div>
          </li>;
        })}</ul>}

      {(selectedRootSummary || !rootSummariesResult.data) && <div className="library-studio">
        {selectedRootSummary && <h2 className="library-detail-title">{selectedRootSummary.root.name}</h2>}
        {selectedRootSummary && !listedFromFiles(selectedRootSummary.root.collectionType) && <aside className="library-attention"><Panel title="Needs attention">
          {([
            ["Waiting to be matched", selectedRootSummary.ingestCounts.discovered, "ingestStatus", "DISCOVERED"],
            ["Couldn’t find details", selectedRootSummary.metadataCounts.failed, "metadataStatus", "FAILED"],
            ["Couldn’t read the file", selectedRootSummary.probeCounts.failed, "probeStatus", "FAILED"],
            ["File is missing", selectedRootSummary.ingestCounts.unavailable ?? 0, "availability", "UNAVAILABLE"],
          ] as const).map(([label,count,key,value])=><div key={key}><span>{label}</span><strong>{count}</strong>{count>0 && <button type="button" className="text-button" aria-label={`Review: ${label}`} onClick={()=>{
            setFilterState({ingestStatus:"",metadataStatus:"",probeStatus:"",availability:"",search:"",[key]:value});
            setFilesOpen(true);
            document.getElementById("library-media-files")?.focus();
          }}>Review</button>}</div>)}
        </Panel>
        <div className="expected-naming">
          <span>Files are matched best when they’re named like this</span><code>{LIBRARY_NAMING[currentKind] ?? "Title.ext"}</code>
        </div></aside>}
        <section className="library-studio__queue" id="library-media-files" tabIndex={-1}>
          {selectedRootSummary && (selectedRootSummary.root.collectionType === "youtube" || selectedRootSummary.root.collectionType === "other") && <OtherLibraryVideos key={selectedRootSummary.root.id} rootId={selectedRootSummary.root.id} />}
          {selectedRootSummary?.root.collectionType === "books" ? <LibraryBooks key={selectedRootSummary.root.id} rootId={selectedRootSummary.root.id} /> : musicRoot ? <Panel title={useAlbumCatalog ? "Player music catalog" : "Music tracks"}>
            {useAlbumCatalog && !folderCountKnown && <p>Showing tracks from all music libraries available to this account.</p>}
            {trackError ? <p role="alert">{trackError.message}</p>
              : !tracks ? <AdminSkeleton label="Loading tracks…" />
              : tracks.length === 0 ? <p>{useAlbumCatalog ? "No tracks are available to this account." : "No audio files found in this folder."}</p>
              : <ul className="detail-list">{tracks.map(track => <li key={track.id}><strong>{track.title}</strong> · {track.artist} · {track.album} · {track.format}</li>)}</ul>}
          </Panel> : <details className="library-files" open={filesOpen} onToggle={event => setFilesOpen(event.currentTarget.open)}>
          <summary>Files <span>Every file found here, with technical details</span></summary>
          <div className="library-files__layout">
          <Panel title="Media files">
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
          </Panel>
          <div className="library-studio__inspector">
          <Panel title="File details">
            {!selectedCandidate ? (
              <EmptyCatalogState
                title="Choose a file"
                body="Select a file above to see its technical details and anything holding it up."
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

                <Panel title="What’s holding it up">
                  {blockedReasonsForCandidate(selectedCandidate, selectedRootSummary).length === 0 ? (
                    <p className="muted-copy">
                      Nothing. This file is ready.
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
                      No technical details yet.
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
          </div>
          </div>
          </details>}
        </section>
      </div>}
    </PageSection>
  );
}
