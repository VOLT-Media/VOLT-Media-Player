import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CombinedError } from "urql";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const refreshMock = vi.fn();
const mutationMock = vi.fn();
const invalidateMock = vi.fn();
let backups: Record<string, unknown>;

vi.mock("urql", async (importOriginal) => ({
  ...(await importOriginal<typeof import("urql")>()),
  useQuery: () => [{ data: { serverBackups: backups }, fetching: false }, refreshMock],
}));

vi.mock("../session", () => ({
  useSession: () => ({ auth: { access_token: "token" } }),
  useSessionClient: () => ({
    mutation: (query: string, variables: unknown) => ({
      toPromise: () => mutationMock(query, variables),
    }),
  }),
  useHandleGraphqlError: () => {},
}));

vi.mock("../invalidation", () => ({
  useInvalidation: () => ({ invalidate: invalidateMock }),
  useReexecuteOnInvalidation: () => {},
}));

const { BackupsPage, inTimezone } = await import("./backups");

const made = Date.UTC(2026, 11, 20, 3, 0);
const backup = {
  fileName: "volt-1.voltbackup",
  sizeBytes: "2048",
  createdAtMs: String(made),
  uploaded: false,
  details: {
    serverName: "Den", serverVersion: "0.1.0", trigger: "SCHEDULED", includesArtwork: true,
    users: "1", libraries: "2", titles: "40",
  },
};
const settings = {
  frequency: "DAILY", weekday: "MONDAY", hour: 3, minute: 0, timezone: "UTC",
  keep: 7, includeArtwork: true, directory: null,
};

function show(overrides: Record<string, unknown> = {}) {
  backups = {
    unsupportedReason: null, directory: "/srv/volt.backups", settings, backups: [backup],
    running: false, nextRunAtMs: String(made + 86_400_000), lastError: null,
    restorePending: false, lastRestore: null, viewerIsOwner: true, ...overrides,
  };
  return render(<BackupsPage />);
}

beforeEach(() => {
  vi.clearAllMocks();
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function showModal() { this.setAttribute("open", ""); };
  mutationMock.mockResolvedValue({ data: {} });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("BackupsPage", () => {
  it("shows the schedule on the admin's own clock and moves the day with it", () => {
    const saved = { ...settings, frequency: "WEEKLY", weekday: "MONDAY", hour: 3, minute: 0, timezone: "UTC" } as const;
    const winter = new Date("2026-12-22T12:00:00Z");
    const summer = new Date("2026-07-01T12:00:00Z");
    expect(inTimezone(saved, "America/New_York", winter)).toMatchObject({ weekday: "SUNDAY", hour: 22, minute: 0, timezone: "America/New_York" });
    expect(inTimezone(saved, "Asia/Kolkata", winter)).toMatchObject({ weekday: "MONDAY", hour: 8, minute: 30 });
    expect(inTimezone(saved, "Europe/London", summer)).toMatchObject({ weekday: "MONDAY", hour: 4, minute: 0 });
    expect(inTimezone({ ...saved, weekday: "SUNDAY", hour: 23 }, "Asia/Tokyo", winter)).toMatchObject({ weekday: "MONDAY", hour: 8 });
    expect(inTimezone({ ...saved, timezone: "Nowhere/Else" }, "Europe/London", winter)).toMatchObject({ hour: 3, timezone: "Nowhere/Else" });
  });

  it("lists what each backup holds and starts a new one", async () => {
    show();
    const table = screen.getByRole("table", { name: "Saved backups" });
    expect(within(table).getByText("1 person, 2 libraries, 40 titles")).toBeTruthy();
    expect(within(table).getByText("Scheduled")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Back up now" }));
    expect(mutationMock.mock.calls[0][0]).toContain("startBackup");
  });

  it("asks for the owner's password before restoring and keeps the dialog open when it is wrong", async () => {
    mutationMock.mockResolvedValueOnce({ error: new CombinedError({ graphQLErrors: ["That password is not right."] }) });
    show();
    await userEvent.click(screen.getByRole("button", { name: /^Restore the backup from/ }));
    const dialog = screen.getByRole("dialog", { name: "Restore this backup?" });
    expect(mutationMock).not.toHaveBeenCalled();

    await userEvent.type(within(dialog).getByLabelText("Your password"), "wrong");
    await userEvent.click(within(dialog).getByRole("button", { name: "Restore and restart" }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("That password is not right.");

    await userEvent.click(within(dialog).getByRole("button", { name: "Restore and restart" }));
    expect(await screen.findByRole("heading", { name: "Restoring your server" })).toBeTruthy();
    expect(mutationMock).toHaveBeenLastCalledWith(expect.stringContaining("restoreBackup"), {
      fileName: "volt-1.voltbackup", password: "wrong",
    });
  });

  it("deletes only after confirmation", async () => {
    show();
    await userEvent.click(screen.getByRole("button", { name: /^Delete the backup from/ }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(mutationMock).not.toHaveBeenCalled();

    await userEvent.click(screen.getByRole("button", { name: /^Delete the backup from/ }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete backup" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("deleteBackup"), { fileName: "volt-1.voltbackup" });
  });

  it("saves a weekly schedule", async () => {
    show();
    await userEvent.selectOptions(screen.getByLabelText("How often"), "WEEKLY");
    await userEvent.selectOptions(screen.getByLabelText("Day"), "FRIDAY");
    await userEvent.click(screen.getByRole("button", { name: "Save schedule" }));
    expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("saveBackupSettings"), {
      input: { ...settings, frequency: "WEEKLY", weekday: "FRIDAY" },
    });
  });

  it("keeps secrets and restores away from admins who are not the owner", () => {
    show({ viewerIsOwner: false });
    expect(screen.queryByRole("button", { name: /^Restore/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Download/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Upload a backup" })).toBeNull();
    expect((screen.getByLabelText("Backup folder") as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByRole("button", { name: "Back up now" })).toBeTruthy();
  });

  it("marks a damaged file and does not offer to restore it", () => {
    show({ backups: [{ ...backup, details: null }] });
    expect(screen.getByText("Can’t be read")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Restore/ })).toBeNull();
    expect(screen.getByRole("button", { name: /^Delete/ })).toBeTruthy();
  });

  it("says when backups are failing, paused or not available", () => {
    show({ lastError: "The disk is full.", nextRunAtMs: null });
    expect(screen.getByRole("alert").textContent).toContain("The disk is full.");
    expect(screen.getByText(/turned off in Tasks/)).toBeTruthy();
    cleanup();

    show({ unsupportedReason: "Use pg_dump." });
    expect(screen.getByText("Use pg_dump.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Back up now" })).toBeNull();
  });
});
