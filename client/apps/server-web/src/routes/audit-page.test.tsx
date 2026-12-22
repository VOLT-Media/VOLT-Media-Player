import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { AuthSnapshot } from "@volt/web-foundation";

const mocks = vi.hoisted(() => ({ nodes: [] as unknown[], total: 0, asked: [] as Array<Record<string, unknown>>, peoplePaused: false }));
vi.mock("urql", async importOriginal => ({
  ...await importOriginal<typeof import("urql")>(),
  useQuery: ({ query, variables, pause }: { query: string; variables?: Record<string, unknown>; pause?: boolean }) => {
    if (query.includes("ActivityPeople")) {
      mocks.peoplePaused = !!pause;
      return [{ data: pause ? undefined : { users: [{ id: "sam", displayName: "Sam", username: "sam" }] }, fetching: false }, vi.fn()];
    }
    mocks.asked.push(variables!);
    return [{ data: { auditLog: { totalCount: mocks.total, nodes: mocks.nodes } }, fetching: false }, vi.fn()];
  },
}));
vi.mock("../session", () => ({ useHandleGraphqlError: () => {} }));
vi.mock("../invalidation", () => ({ useReexecuteOnInvalidation: () => {}, useJobEvents: () => {} }));

import { activityNote, activitySentence, type ActivityEntry } from "../activity-sentences";
import { AuditPage } from "./audit-page";

const admin = { viewer: { profile: { role: "admin" } }, access: { global: [] } } as unknown as AuthSnapshot;
const reader = { viewer: { profile: { role: "user" } }, access: { global: ["operations_read"] } } as unknown as AuthSnapshot;

const entry = (action: string, over: Partial<ActivityEntry> = {}): ActivityEntry => ({
  action, outcome: "SUCCEEDED", origin: "GRAPHQL", actor: { userId: "olive", isSystem: false }, actorName: "Olive", deviceName: null,
  resource: null, resourceName: null, target: null, targetName: null, summaryJson: {}, ...over,
});
const onSam = { resource: { kind: "user", id: "sam" }, resourceName: "Sam" };

beforeEach(() => { mocks.nodes = []; mocks.total = 0; mocks.asked = []; });
afterEach(cleanup);

describe("activity sentences", () => {
  it.each<[string, ActivityEntry]>([
    ["Olive signed in on Living room TV.", entry("sign_in", { deviceName: "Living room TV" })],
    ["Someone couldn’t sign in as sam.", entry("sign_in_failed", { outcome: "FAILED", actorName: null, actor: { userId: null, isSystem: false }, summaryJson: { attempted_username: "sam" } })],
    ["Olive added Sam as a new person.", entry("create_user", onSam)],
    ["Olive made Sam an admin.", entry("set_user_role", { ...onSam, summaryJson: { next_role: "admin" } })],
    ["Olive turned Sam’s account off.", entry("set_user_disabled", { ...onSam, summaryJson: { disabled: true } })],
    ["Olive changed which libraries Sam can see.", entry("set_user_library_access", onSam)],
    ["Olive changed their display name.", entry("set_user_display_name", { resource: { kind: "user", id: "olive" }, resourceName: "Olive" })],
    ["Olive tried to remove Sam, but wasn’t allowed to.", entry("delete_user", { ...onSam, outcome: "DENIED" })],
    ["Olive tried to do something they aren’t allowed to do.", entry("authorization_denied", { outcome: "DENIED", summaryJson: { attempted_action: "delete_user" } })],
    ["Olive renamed the library Films to Cinema.", entry("rename_library_root", { summaryJson: { previous_name: "Films", name: "Cinema" } })],
    ["Olive started Harbour Lights.", entry("start_playback", { resourceName: "Harbour Lights" })],
    ["Olive started a title that is no longer here.", entry("start_playback")],
    ["Olive stopped Sam’s stream of Harbour Lights.", entry("stop_stream", { resourceName: "Harbour Lights", targetName: "Sam" })],
    ["VOLT made a backup.", entry("backup_created", { origin: "SYSTEM", actorName: null, actor: { userId: null, isSystem: true } })],
    ["Olive started the task “Match titles”.", entry("run_job_now", { summaryJson: { job_id: "library.resolve_pending_metadata" } })],
    ["VOLT let Study PC connect automatically.", entry("approve_client", { actorName: null, summaryJson: { name: "Study PC", automatic: "trusted_loopback" } })],
    ["Olive: water the plants.", entry("garden.water_the_plants")],
  ])("%s", (sentence, value) => expect(activitySentence(value)).toBe(sentence));

  it("adds why a sign-in failed and what an admin's message said", () => {
    expect(activityNote(entry("sign_in_failed", { summaryJson: { reason_code: "invalid_credentials" } }))).toBe("The username or password was wrong.");
    expect(activityNote(entry("stop_stream", { summaryJson: { message: "Bedtime" } }))).toBe("Message: “Bedtime”");
    expect(activityNote(entry("stop_stream", { summaryJson: { message: null } }))).toBeNull();
  });
});

describe("AuditPage", () => {
  const show = (auth = admin, path = "/admin/audit") => render(<MemoryRouter initialEntries={[path]}><AuditPage auth={auth} /></MemoryRouter>);
  const node = (eventSequence: number, occurredAtMs: number) => ({ ...entry("sign_out"), eventSequence, occurredAtMs, actor: { userId: "olive", isSystem: false, requestIsRemote: false } });

  it("hides background activity and filters by person and type from the first page", async () => {
    mocks.total = 120;
    mocks.nodes = [node(2, Date.now()), node(1, Date.now() - 86_400_000)];
    show(admin, "/admin/audit?from=50");
    expect(mocks.asked.at(-1)).toEqual({ filter: { hideRoutine: true }, page: { limit: 50, offset: 50 } });
    expect(screen.getByRole("region", { name: "Today" }).textContent).toContain("Olive signed out.");
    expect(screen.getByRole("region", { name: "Yesterday" })).toBeTruthy();

    await userEvent.selectOptions(screen.getByLabelText("Person"), "Sam");
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Watching");
    await userEvent.click(screen.getByRole("checkbox", { name: /Show background activity/ }));
    expect(mocks.asked.at(-1)).toEqual({ filter: { hideRoutine: false, involvesUserId: "sam", kind: "WATCHING" }, page: { limit: 50, offset: 0 } });

    await userEvent.click(screen.getByRole("button", { name: "Older" }));
    expect(mocks.asked.at(-1)).toMatchObject({ page: { offset: 50 } });
  });

  it("leaves out the person filter for people who can't list accounts", () => {
    show(reader);
    expect(mocks.peoplePaused).toBe(true);
    expect(screen.queryByLabelText("Person")).toBeNull();
    expect(screen.getByText("Nothing here yet")).toBeTruthy();
  });
});
