import type { ReactNode } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

afterEach(cleanup);

import type { AuthSnapshot } from "@volt/web-foundation";

const useQueryMock = vi.fn();
const mutation = vi.fn();
const updateManagedLibrary = vi.fn();
const deleteManagedLibrary = vi.fn();

vi.mock("./library-management", () => ({
  createManagedLibrary: vi.fn(),
  updateManagedLibrary,
  deleteManagedLibrary,
}));

vi.mock("urql", () => ({
  useQuery: useQueryMock,
}));

vi.mock("../session", () => ({
  useSessionClient: () => ({
    mutation,
  }),
  useHandleGraphqlError: () => {},
}));

vi.mock("../invalidation", () => ({
  useInvalidation: () => ({ invalidate: vi.fn() }),
  useJobEvents: () => {},
  useReexecuteOnInvalidation: () => {},
}));

vi.mock("@volt/web-ui", async (importOriginal) => ({
  rich: (await importOriginal<typeof import("@volt/web-ui")>()).rich,
  EmptyCatalogState: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  ),
  FullPageMessage: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h1>{title}</h1>
      <p>{body}</p>
    </div>
  ),
  PageSection: ({
    title,
    description,
    children,
    actions,
  }: {
    title: string;
    description: string;
    children: ReactNode;
    actions?: ReactNode;
  }) => (
    <section>
      <h1>{title}</h1>
      <p>{description}</p>
      {actions}
      {children}
    </section>
  ),
  Panel: ({ title, children }: { title: string; children: ReactNode }) => (
    <section>
      <h2>{title}</h2>
      {children}
    </section>
  ),
}));

function queryResult(data: unknown) {
  return [{ data, error: undefined, fetching: false }, vi.fn()] as const;
}

function setQueryMap(map: {
  rootSummaries: ReturnType<typeof queryResult>;
  candidates: ReturnType<typeof queryResult>;
  jobs: ReturnType<typeof queryResult>;
  jobRuns: ReturnType<typeof queryResult>;
}) {
  useQueryMock.mockImplementation((options: { query: string }) => {
    if (options.query.includes("libraryRootPipelineSummaries")) {
      return map.rootSummaries;
    }
    if (options.query.includes("libraryIngestCandidates")) {
      return map.candidates;
    }
    if (options.query.includes("jobRuns")) {
      return map.jobRuns;
    }
    return map.jobs;
  });
}

const libraryAdminAuth: AuthSnapshot = {
  is_authenticated: true,
  viewer: {
    profile: {
      id: "user-1",
      username: "library-admin",
      display_name: "Library Admin",
      role: "operator",
      disabled: false,
    },
    policy: {
      remote_access_allowed: true,
      playback_allowed: true,
      download_allowed: true,
      transcoding_allowed: true,
      max_active_sessions: null,
    },
  },
  access: {
    global: ["library_admin"],
    libraries: [],
    devices: [],
    sessions: [],
  },
  session: {
    id: "session-1",
    user_id: "user-1",
    device_id: "browser",
    authentication_method: "local_password",
    last_seen_at: Date.now(),
    revoked: false,
  },
  access_token: "token",
  access_token_expires_at_ms: Date.now() + 10_000,
};

const operationsAuth: AuthSnapshot = {
  ...libraryAdminAuth,
  access: {
    ...libraryAdminAuth.access,
    global: ["library_admin", "operations_read", "operations_manage"],
  },
};

describe("LibraryPage", () => {
  beforeEach(() => {
    useQueryMock.mockReset();
    updateManagedLibrary.mockReset();
    deleteManagedLibrary.mockReset();
    HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  });

  it("lets a library administrator edit a legacy library and confirm or cancel deletion", async () => {
    const library = { id: "legacy", name: "Family", collectionType: "homevideos", paths: ["/family", "/more"] };
    updateManagedLibrary.mockResolvedValue({ ...library, name: "Family videos" });
    deleteManagedLibrary.mockRejectedValueOnce(new Error("Scan is active")).mockResolvedValueOnce(undefined);
    setQueryMap({
      rootSummaries: queryResult({ libraryRootPipelineSummaries: [{
        root: { ...library, path: "/family", enabled: true },
        ingestCounts: { total: 0, discovered: 0 },
        metadataCounts: { failed: 0 },
        probeCounts: { pending: 0, failed: 0 },
        seekArtifactCounts: { pending: 0 },
      }] }),
      candidates: queryResult({ libraryIngestCandidates: { nodes: [], totalCount: 0 } }),
      jobs: queryResult(undefined),
      jobRuns: queryResult(undefined),
    });
    const { LibraryPage } = await import("./library-page");
    render(<LibraryPage auth={libraryAdminAuth} />);
    const edit = await screen.findByRole("button", { name: "Edit Family" });
    await waitFor(() => expect(edit).toBeEnabled());
    fireEvent.click(edit);
    expect(screen.getByRole("dialog", { name: "Edit library" })).toBeVisible();
    expect(screen.getByLabelText("Folder on the server 2")).toHaveValue("/more");
    fireEvent.change(screen.getByLabelText("Library name"), { target: { value: "Family videos" } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(updateManagedLibrary).toHaveBeenCalledWith("token", "legacy", {
      name: "Family videos", collectionType: "homevideos", paths: ["/family", "/more"],
    });
    const remove = screen.getByRole("button", { name: "Delete Family" });
    fireEvent.click(remove);
    let dialog = within(screen.getByRole("dialog", { name: "Delete library?" }));
    expect(dialog.getByText(/media files will stay in their folders/)).toBeVisible();
    expect(dialog.getByRole("button", { name: "Cancel" })).toHaveFocus();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(deleteManagedLibrary).not.toHaveBeenCalled();
    fireEvent.click(remove);
    dialog = within(screen.getByRole("dialog", { name: "Delete library?" }));
    fireEvent.click(dialog.getByRole("button", { name: "Delete library" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("Scan is active");
    fireEvent.click(dialog.getByRole("button", { name: "Delete library" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(deleteManagedLibrary).toHaveBeenLastCalledWith("token", "legacy");
  });

  it("invites a new server to add its first library, straight into the form when asked", async () => {
    setQueryMap({ rootSummaries: queryResult({ libraryRootPipelineSummaries: [] }), candidates: queryResult({ libraryIngestCandidates: { nodes: [], totalCount: 0 } }), jobs: queryResult(undefined), jobRuns: queryResult(undefined) });
    const { LibraryPage } = await import("./library-page");
    const view = render(<LibraryPage auth={operationsAuth} />);
    expect(screen.getByText("Add your first library")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Choose a folder" }));
    expect(screen.getByRole("dialog", { name: "Add a library" })).toBeVisible();
    view.unmount();
    render(<LibraryPage auth={operationsAuth} startAdding />);
    expect(screen.getByRole("dialog", { name: "Add a library" })).toBeVisible();
  });

  it("scans every library that is turned on from one button", async () => {
    const summary = (id: string, enabled: boolean) => ({
      root: { id, name: id, path: `/${id}`, enabled, scanJobId: `library.scan_root.${id}` },
      ingestCounts: { total: 0, discovered: 0, resolved: 0, unavailable: 0 }, metadataCounts: { failed: 0 }, probeCounts: { pending: 0, failed: 0 }, seekArtifactCounts: { pending: 0 },
    });
    setQueryMap({ rootSummaries: queryResult({ libraryRootPipelineSummaries: [summary("films", true), summary("old", false), summary("shows", true)] }), candidates: queryResult({ libraryIngestCandidates: { nodes: [], totalCount: 0 } }), jobs: queryResult(undefined), jobRuns: queryResult(undefined) });
    mutation.mockReset();
    mutation.mockReturnValue({ toPromise: async () => ({ data: { runJobNow: { disposition: "QUEUED" } } }) });
    const { LibraryPage } = await import("./library-page");
    render(<LibraryPage auth={operationsAuth} />);
    fireEvent.click(screen.getByRole("button", { name: "Scan all" }));
    expect(await screen.findByText(/Scanning every library/)).toBeVisible();
    expect(mutation.mock.calls.map(call => call[1].id)).toEqual(["library.scan_root.films", "library.scan_root.shows"]);
  });

  it("distinguishes a pending request and server error from an empty library", async () => {
    useQueryMock.mockReturnValue([{ data: undefined, fetching: true }, vi.fn()]);
    const { LibraryPage } = await import("./library-page");
    const view = render(<LibraryPage auth={libraryAdminAuth} />);
    expect(screen.getByText("Loading library status…")).toBeVisible();
    expect(screen.queryByText("No library roots")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Ingest state")).toBeInTheDocument();
    expect(screen.queryByText(/1-0 of 0/)).not.toBeInTheDocument();
    useQueryMock.mockReturnValue([{ data: undefined, fetching: false, error: { message: "Server unavailable" } }, vi.fn()]);
    view.rerender(<LibraryPage auth={libraryAdminAuth} />);
    expect(screen.getAllByRole("alert")[0]).toHaveTextContent("Server unavailable");
    expect(screen.queryByText("No library roots")).not.toBeInTheDocument();
  });

  it("renders the ingest studio in read-only mode for library admins without operations access", async () => {
    setQueryMap({
      rootSummaries: queryResult({
        libraryRootPipelineSummaries: [
          {
            root: {
              id: "root-1",
              name: "Movies",
              path: "/srv/media/movies",
              enabled: true,
              scanJobId: "library.scan_root.root-1",
            },
            ingestCounts: {
              total: 1,
              discovered: 1,
              resolved: 0,
              unavailable: 0,
            },
            metadataCounts: {
              pending: 1,
              complete: 0,
              failed: 0,
            },
            probeCounts: {
              pending: 1,
              ready: 0,
              failed: 0,
            },
            seekArtifactCounts: {
              ready: 0,
              pending: 0,
              failed: 0,
            },
          },
        ],
      }),
      candidates: queryResult({
        libraryIngestCandidates: {
          totalCount: 1,
          nodes: [
            {
              id: "candidate-1",
              libraryRootId: "root-1",
              ingestStatus: "DISCOVERED",
              metadataStatus: "PENDING",
              discoveredAtMs: 1,
              updatedAtMs: 2,
              unavailableAtMs: null,
              mediaSource: {
                id: "source-1",
                ownerKind: null,
                ownerId: null,
                path: "/srv/media/movies/Arrival (2016).mp4",
                relativePath: "Arrival (2016).mp4",
                displayName: "Arrival (2016)",
                fileSizeBytes: 1024,
                modifiedAtMs: 3,
                sourceSignatureScheme: "test",
                sourceSignatureValue: "abc123",
                availability: "AVAILABLE",
                probeStatus: "PENDING",
                probeError: null,
                technicalDetails: null,
              },
            },
          ],
        },
      }),
      jobs: queryResult(undefined),
      jobRuns: queryResult(undefined),
    });

    const { LibraryPage } = await import("./library-page");
    render(<LibraryPage auth={libraryAdminAuth} />);

    await waitFor(() => {
      expect(screen.getAllByText("Movies").length).toBeGreaterThan(0);
    });

    expect(screen.getAllByText("Arrival (2016)").length).toBeGreaterThan(0);
    expect(screen.getByText("This file hasn’t been checked yet.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Scan Movies" })).not.toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Libraries" })).toHaveTextContent("Matching titles · 0 of 1");
    const files = screen.getByText("Files").closest("details")!;
    expect(files.open).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Review: Waiting to be matched" }));
    expect(files.open).toBe(true);
    expect(screen.getByLabelText("Ingest state")).toHaveValue("DISCOVERED");
  });

  it.each([false, true])("shows music tracks with a pre-inventory server: %s", async (legacy) => {
    const root = { id: "music", name: "My music", path: "/music", collectionType: "music", enabled: true, scanJobId: "library.scan_root.music" };
    useQueryMock.mockImplementation(({ query }: { query: string }) => {
      if (query.includes("libraryRootPipelineSummaries")) return queryResult({
        libraryRootPipelineSummaries: [{ root, ingestCounts: { total: 0, discovered: 0 }, metadataCounts: { failed: 0 }, probeCounts: { failed: 0 }, seekArtifactCounts: { pending: 0 } }],
      });
      if (legacy && query.includes("libraryMusicTracks")) {
        const message = 'Unknown field "libraryMusicTracks" on type "QueryRoot".';
        return [{ error: { message, graphQLErrors: [{ message }] }, fetching: false }, vi.fn()];
      }
      if (query.includes("AdminMusicAlbumCatalog")) return queryResult({
        musicAlbums: [{ title: "Singles", tracks: [{ id: "track", title: "ALONE", artist: "Witt Lowry", format: "OPUS" }] }],
      });
      if (query.includes("libraryMusicTracks")) return queryResult({
        libraryMusicTracks: [{ id: "track", title: "ALONE", artist: "Witt Lowry", album: "Singles", format: "OPUS" }],
      });
      return queryResult({ jobs: { nodes: [] }, libraryIngestCandidates: { nodes: [], totalCount: 0 } });
    });
    const { LibraryPage } = await import("./library-page");
    render(<LibraryPage auth={libraryAdminAuth} />);
    expect(await screen.findByText("ALONE")).toBeVisible();
    expect(screen.getByRole("heading", { name: legacy ? "Player music catalog" : "Music tracks" })).toBeVisible();
    expect(screen.queryByLabelText("Ingest state")).not.toBeInTheDocument();
  });

  it("shows how far matching has come and keeps asking until it is done", async () => {
    vi.useFakeTimers();
    try {
      const summary = (
        name: string,
        counts: { total: number; discovered: number; unreadable?: number; unmatched?: number },
        collectionType = "movies",
      ) => ({
        root: { id: name, name, path: `/srv/${name}`, enabled: true, collectionType, scanJobId: `library.scan_root.${name}` },
        ingestCounts: { total: counts.total, discovered: counts.discovered, resolved: counts.total - counts.discovered, unavailable: 0 },
        metadataCounts: { pending: 0, complete: 0, failed: counts.unmatched ?? 0 },
        probeCounts: { pending: 0, ready: 0, failed: counts.unreadable ?? 0 },
        seekArtifactCounts: { ready: 0, pending: 0, failed: 0 },
      });
      const show = (films: ReturnType<typeof summary>) => {
        const rootSummaries = queryResult({
          libraryRootPipelineSummaries: [
            films,
            // Nothing more happens to files that can’t be read or matched.
            summary("Shows", { total: 9, discovered: 3, unreadable: 2, unmatched: 1 }),
            summary("Songs", { total: 9, discovered: 9 }, "music"),
          ],
        });
        setQueryMap({
          rootSummaries,
          candidates: queryResult({ libraryIngestCandidates: { totalCount: 0, nodes: [] } }),
          jobs: queryResult({ jobs: { nodes: [] } }),
          jobRuns: queryResult({ jobRuns: { nodes: [] } }),
        });
        return rootSummaries[1];
      };
      const { LibraryPage } = await import("./library-page");

      const reload = show(summary("Films", { total: 3000, discovered: 1800 }));
      const page = render(<LibraryPage auth={libraryAdminAuth} />);
      const bars = screen.getAllByRole("progressbar");
      expect(bars).toHaveLength(1);
      expect(bars[0]?.getAttribute("aria-label")).toBe("Matching titles in Films");
      expect(bars[0]?.getAttribute("value")).toBe("1200");
      expect(bars[0]?.getAttribute("max")).toBe("3000");
      expect(screen.getByText(/Matching titles · 1.?200 of 3.?000/)).toBeTruthy();
      vi.advanceTimersByTime(10_000);
      expect(reload).toHaveBeenCalledTimes(2);

      const reloadDone = show(summary("Films", { total: 3000, discovered: 0 }));
      page.rerender(<LibraryPage auth={libraryAdminAuth} />);
      expect(screen.queryByRole("progressbar")).toBeNull();
      vi.advanceTimersByTime(20_000);
      expect(reloadDone).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("scans a library and shows technical details when operations access is available", async () => {
    setQueryMap({
      rootSummaries: queryResult({
        libraryRootPipelineSummaries: [
          {
            root: {
              id: "root-1",
              name: "Movies",
              path: "/srv/media/movies",
              enabled: true,
              scanJobId: "library.scan_root.root-1",
            },
            ingestCounts: {
              total: 1,
              discovered: 0,
              resolved: 1,
              unavailable: 0,
            },
            metadataCounts: {
              pending: 0,
              complete: 1,
              failed: 0,
            },
            probeCounts: {
              pending: 0,
              ready: 1,
              failed: 0,
            },
            seekArtifactCounts: {
              ready: 0,
              pending: 1,
              failed: 0,
            },
          },
        ],
      }),
      candidates: queryResult({
        libraryIngestCandidates: {
          totalCount: 1,
          nodes: [
            {
              id: "candidate-1",
              libraryRootId: "root-1",
              ingestStatus: "RESOLVED",
              metadataStatus: "COMPLETE",
              discoveredAtMs: 1,
              updatedAtMs: 2,
              unavailableAtMs: null,
              mediaSource: {
                id: "source-1",
                ownerKind: "MOVIE",
                ownerId: "movie-1",
                path: "/srv/media/movies/Arrival (2016).mp4",
                relativePath: "Arrival (2016).mp4",
                displayName: "Arrival (2016)",
                fileSizeBytes: 1024,
                modifiedAtMs: 3,
                sourceSignatureScheme: "test",
                sourceSignatureValue: "abc123",
                availability: "AVAILABLE",
                probeStatus: "READY",
                probeError: null,
                technicalDetails: {
                  durationMs: 1000,
                  container: "mp4",
                  videoCodec: "h264",
                  videoProfile: "High",
                  videoLevel: "4.1",
                  videoBitDepth: 8,
                  videoRefFrames: 4,
                  videoIsInterlaced: false,
                  videoRotationDegrees: null,
                  videoSampleAspectRatio: "1:1",
                  videoDisplayAspectRatio: "16:9",
                  videoIsAnamorphic: false,
                  videoChromaSubsampling: "4:2:0",
                  width: 1920,
                  height: 1080,
                  frameRate: 23.976,
                  bitrateBps: 2_500_000,
                  audioTracks: [
                    {
                      streamIndex: 1,
                      codec: "aac",
                      language: "eng",
                      channels: 2,
                      bitrateBps: 192_000,
                      sampleRateHz: 48_000,
                      bitDepth: 16,
                      channelLayout: "stereo",
                      isDefault: true,
                      title: "Stereo",
                    },
                  ],
                  subtitleTracks: [
                    {
                      streamIndex: 2,
                      codec: "subrip",
                      language: "eng",
                      isDefault: false,
                      isForced: false,
                      isSdh: false,
                      title: "English",
                      deliveryKind: "EXTERNAL_TEXT",
                    },
                  ],
                },
              },
            },
          ],
        },
      }),
      jobs: queryResult({
        jobs: {
          nodes: [
            {
              id: "library.probe_pending_sources",
              displayName: "Probe pending sources",
              description: "Probe",
              enabled: true,
              deferredUntilMs: null,
              nextRunAtMs: null,
              lastRunId: "run-1",
              lastRunState: "RUNNING",
              lastRunStartedAtMs: null,
              lastRunFinishedAtMs: null,
              lastRunErrorCode: null,
              supportsCancellation: true,
              registrationState: "REGISTERED",
            },
          ],
        },
      }),
      jobRuns: queryResult({
        jobRuns: {
          nodes: [
            {
              id: "run-1",
              state: "RUNNING",
              queuedAtMs: 1,
              startedAtMs: 2,
              finishedAtMs: null,
              progressPercent: 50,
              progressMessage: "Halfway through probe batch",
              resultSummaryJson: { attemptedSources: 10, succeededSources: 5 },
              errorCode: null,
              errorMessage: null,
              supportsCancellation: true,
            },
          ],
        },
      }),
    });

    const { LibraryPage } = await import("./library-page");
    render(<LibraryPage auth={operationsAuth} />);

    mutation.mockReturnValue({ toPromise: async () => ({ data: { runJobNow: { disposition: "RETURNED_ACTIVE" } } }) });
    fireEvent.click(await screen.findByRole("button", { name: "Scan Movies" }));
    expect(mutation).toHaveBeenCalledWith(expect.stringContaining("runJobNow"), { id: "library.scan_root.root-1" });
    expect(await screen.findByText("A scan is already active for Movies.")).toBeInTheDocument();

    expect(screen.getByText("Audio tracks")).toBeInTheDocument();
    expect(screen.getAllByText(/aac/i).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/external_text/i).length).toBeGreaterThan(0);
    expect(screen.getByText("Preview pictures for this library are still being made.")).toBeInTheDocument();
  });
});
