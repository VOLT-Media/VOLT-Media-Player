import type { ReactNode } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AuthSnapshot } from "@volt/web-foundation";

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
const invalidateMock = vi.fn();

vi.mock("urql", async (importOriginal) => ({
  ...await importOriginal<typeof import("urql")>(),
  useQuery: useQueryMock,
}));

vi.mock("../session", () => ({
  useSessionClient: () => ({
    mutation: mutationMock,
  }),
  useHandleGraphqlError: () => {},
}));

vi.mock("../invalidation", () => ({
  useInvalidation: () => ({ invalidate: invalidateMock }),
  useReexecuteOnInvalidation: () => {},
}));

vi.mock("../ui", () => ({
  EmptyCatalogState: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  ),
  PageSection: ({
    title,
    description,
    children,
  }: {
    title: string;
    description: string;
    children: ReactNode;
  }) => (
    <section>
      <h1>{title}</h1>
      <p>{description}</p>
      {children}
    </section>
  ),
  Panel: ({ title, children }: { title: string; children: ReactNode }) => (
    <section>
      <h2>{title}</h2>
      {children}
    </section>
  ),
  KeyValueList: ({
    items,
  }: {
    items: Array<{ label: string; value: ReactNode }>;
  }) => (
    <dl>
      {items.map((item) => (
        <div key={item.label}>
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  ),
  StatTile: ({
    label,
    value,
    hint,
  }: {
    label: string;
    value: ReactNode;
    hint?: ReactNode;
  }) => (
    <div>
      <strong>{label}</strong>
      <span>{value}</span>
      {hint ? <small>{hint}</small> : null}
    </div>
  ),
  StatusChip: ({
    children,
  }: {
    children: ReactNode;
    tone?: string;
  }) => <span>{children}</span>,
  formatTimestamp: (value: number | null | undefined) =>
    value == null ? "Never" : `ts:${value}`,
}));

function queryResult(data: unknown) {
  return [{ data, error: undefined, fetching: false }, vi.fn()] as const;
}

const baseStatus = {
  state: "READY",
  policyMode: "AUTOMATIC" as const,
  encodingProfile: "NORMAL" as const,
  forcedStackKind: null,
  hostFingerprint: "darwin:arm64:test",
  ffmpegBinaryPath: "/tools/ffmpeg",
  ffmpegVersion: "7.0-test",
  fixtureBundleVersion: "modern-core-v1",
  fixtureBundleDigest: "digest-123",
  lastCompletedValidationAtMs: 1234,
  validationInProgress: false,
  recommendation: {
    selectionReason: "AUTOMATIC_HIGHEST_RANKED_VALIDATED",
    summary: "Volt selected Quick Sync.",
    executionPath: {
      mode: "FULL_HARDWARE",
      stackKind: "QSV",
      deviceName: "qsv",
      devicePath: null,
    },
  },
  hostDevices: [
    {
      id: "system",
      displayName: "System GPU",
      renderNode: null,
      driver: null,
      stacks: ["QSV"],
    },
  ],
  stacks: [
    {
      stackKind: "QSV",
      validationState: "VALIDATED",
      applicable: true,
      deviceName: "qsv",
      devicePath: null,
      supportsFullHardware: true,
      supportsEncodeOnlyHybrid: true,
      supportsH264Encode: true,
      supportsResize: true,
      activeWorkers: 1,
      softLimit: null,
      atCapacity: false,
      quarantineUntilMs: null,
      lastValidatedAtMs: 1234,
      recentStartupFailures: 0,
      lastErrorSummary: null,
      decodeProfiles: [
        {
          profileKey: "H264_8BIT",
          validationState: "VALIDATED",
          fullHardwareSupported: true,
          lastValidatedAtMs: 1234,
          lastErrorSummary: null,
        },
      ],
    },
    {
      stackKind: "VAAPI",
      validationState: "UNAVAILABLE",
      applicable: false,
      deviceName: null,
      devicePath: null,
      supportsFullHardware: false,
      supportsEncodeOnlyHybrid: false,
      supportsH264Encode: false,
      supportsResize: false,
      activeWorkers: 0,
      softLimit: null,
      atCapacity: false,
      quarantineUntilMs: null,
      lastValidatedAtMs: null,
      recentStartupFailures: 0,
      lastErrorSummary: null,
      decodeProfiles: [],
    },
  ],
};

const readOnlyAuth: AuthSnapshot = {
  is_authenticated: true,
  viewer: {
    profile: {
      id: "user-1",
      username: "ops-reader",
      display_name: "Ops Reader",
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
    global: ["operations_read"],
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
  access_token_expires_at_ms: Date.now() + 30_000,
};

const manageAuth: AuthSnapshot = {
  ...readOnlyAuth,
  access: {
    ...readOnlyAuth.access,
    global: ["operations_read", "operations_manage"],
  },
};

describe("HardwareAccelerationPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    useQueryMock.mockReset();
    mutationMock.mockReset();
    invalidateMock.mockReset();
    mutationMock.mockImplementation((query: string, variables?: unknown) => ({
      toPromise: async () => ({
        data: query.includes("setHardwareAccelerationPolicy")
          ? { setHardwareAccelerationPolicy: { policyMode: (variables as { input?: { policyMode?: string } })?.input?.policyMode ?? "AUTOMATIC" } }
          : { revalidateHardwareAcceleration: { validationInProgress: true } },
      }),
    }));
  });

  it("shows simple CPU/GPU and profile choices, with read-only controls protected", async () => {
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: baseStatus }));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={readOnlyAuth} />);
    expect(screen.getByRole("heading", { name: "Playback & encoding" })).toBeVisible();
    expect(screen.getByRole("radio", { name: /^CPU/ })).toBeDisabled();
    expect(screen.getByRole("radio", { name: /^GPU/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /^Normal/ })).toBeChecked();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled();
    expect(screen.getByText("Only a server administrator can change these settings.")).toBeVisible();
    expect(screen.getByText("H.264 8-bit")).not.toBeVisible();
    expect(screen.queryByText("Force stack")).toBeNull();
  });

  it("saves CPU and Quality together on the server", async () => {
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: baseStatus }));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^CPU/ }));
    fireEvent.click(screen.getByRole("radio", { name: /^Quality/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("setHardwareAccelerationPolicy"), {input:{policyMode:"SOFTWARE_ONLY", forcedStackKind:null, encodingProfile:"QUALITY"}}));
    expect(await screen.findByText(/Settings saved/)).toBeVisible();
    expect(invalidateMock).toHaveBeenCalledWith(["operations", "audit"]);
  });

  it("keeps the GPU preference and allows discarding unsaved changes", async () => {
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: baseStatus }));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^Performance/ }));
    fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
    expect(screen.getByRole("radio", { name: /^Normal/ })).toBeChecked();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled();
    fireEvent.click(screen.getByRole("radio", { name: /^Performance/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledWith(expect.any(String), {input:{policyMode:"AUTOMATIC",forcedStackKind:null,encodingProfile:"PERFORMANCE"}}));
  });

  it("preserves unsaved choices during a hardware status refresh", async () => {
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: baseStatus }));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    const view = render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^Quality/ }));
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: {...baseStatus, lastCompletedValidationAtMs:9999} }));
    view.rerender(<HardwareAccelerationPage auth={manageAuth} />);
    expect(screen.getByRole("radio", { name: /^Quality/ })).toBeChecked();
    expect(screen.getByText("Unsaved changes")).toBeVisible();
  });

  it("handles failed saves without claiming success or losing edits", async () => {
    useQueryMock.mockReturnValue(queryResult({ hardwareAccelerationStatus: baseStatus }));
    mutationMock.mockReturnValue({toPromise:async()=>({error:new Error("Server offline")})});
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^Quality/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t update playback settings");
    expect(screen.queryByText(/Settings saved/)).toBeNull();
    expect(screen.getByRole("radio", { name: /^Quality/ })).toBeChecked();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeEnabled();
  });

  it("preserves a specific GPU choice when only the preference changes", async () => {
    useQueryMock.mockReturnValue(queryResult({hardwareAccelerationStatus:{...baseStatus,policyMode:"FORCE_STACK",forcedStackKind:"QSV"}}));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^Quality/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledWith(expect.any(String), {input:{policyMode:"FORCE_STACK",forcedStackKind:"QSV",encodingProfile:"QUALITY"}}));
  });

  it("checks hardware without saving a draft", async () => {
    useQueryMock.mockReturnValue(queryResult({hardwareAccelerationStatus:baseStatus}));
    const { HardwareAccelerationPage } = await import("./hardware-acceleration-page");
    render(<HardwareAccelerationPage auth={manageAuth} />);
    fireEvent.click(screen.getByRole("radio", { name: /^Quality/ }));
    fireEvent.click(screen.getByRole("button", { name: "Check hardware" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("revalidateHardwareAcceleration"), {}));
    expect(mutationMock).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("radio", { name: /^Quality/ })).toBeChecked();
  });
});
