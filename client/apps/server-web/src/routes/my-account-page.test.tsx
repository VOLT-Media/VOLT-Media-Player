import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { AuthSnapshot } from "@volt/web-foundation";

const candidates=vi.hoisted(()=>vi.fn());
vi.mock("urql",async importOriginal=>({...(await importOriginal<typeof import("urql")>()),useQuery:candidates}));
candidates.mockReturnValue([{data:{users:[]}},vi.fn()]);
const rotate = vi.fn(async () => ({}));
const mutation = vi.fn(async (_query: string, _variables: unknown) => ({ data: { changeMyPassword: {} } }));
vi.mock("../session", () => ({
  useSession: () => ({applyBrowserSession: vi.fn(), clearBrowserSession: vi.fn(), refreshBrowserSession: rotate}),
  useSessionClient: () => ({mutation: (q:string,v:unknown) => ({toPromise: () => mutation(q,v)})}),
}));
vi.mock("../invalidation", () => ({useInvalidation: () => ({invalidate: vi.fn()})}));
import { CombinedError } from "urql";
import { MyAccountPage } from "./my-account-page";
import { historyCsv } from "./user-history-page";

const auth={viewer:{profile:{id:"owner",display_name:"Owner"}}} as AuthSnapshot;
afterEach(() => {cleanup();vi.clearAllMocks()});

it("requires matching passwords and confirms token rotation on the page",async () => {
  const user=userEvent.setup();
  render(<MyAccountPage auth={auth}/>);
  await user.type(screen.getByLabelText("Current password"),"old password");
  await user.type(screen.getByLabelText("New password",{exact:true}),"new password");
  await user.type(screen.getByLabelText("Confirm new password"),"wrong");
  expect(screen.getByRole("button",{name:"Change password"})).toBeDisabled();
  expect(screen.getByText("Passwords do not match.")).toBeVisible();
  await user.clear(screen.getByLabelText("Confirm new password"));
  await user.type(screen.getByLabelText("Confirm new password"),"new password");
  await user.click(screen.getByRole("button",{name:"Change password"}));
  expect(mutation).toHaveBeenCalledWith(expect.any(String),{input:{currentPassword:"old password",newPassword:"new password"}});
  mutation.mockResolvedValueOnce({ error: new CombinedError({ graphQLErrors: [{ message: "server words", extensions: { code: "PASSWORD_TOO_COMMON" } }] }) } as never);
  await user.type(screen.getByLabelText("Current password"),"new password");
  await user.type(screen.getByLabelText("New password",{exact:true}),"password1");
  await user.type(screen.getByLabelText("Confirm new password"),"password1");
  await user.click(screen.getByRole("button",{name:"Change password"}));
  expect(await screen.findByRole("alert")).toHaveTextContent("That password is easy to guess. Choose a less common one.");
  await user.click(screen.getByRole("button",{name:"Refresh this browser session"}));expect(rotate).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button",{name:"Confirm rotation"}));expect(rotate).toHaveBeenCalledOnce();
});

it("exports quoted CSV with interoperable timestamps and literal external titles",() => {
  const rows=historyCsv([{id:"s",userId:"u",userName:"Owner",deviceName:'Living, "Room"',platform:"web",title:"=1+1",mode:"direct_file",state:"ended",positionMs:1200,runtimeMs:null,startedAtMs:1000,updatedAtMs:2000,active:false}]);
  expect(rows).toContain('"\'=1+1"');expect(rows).toContain('"Living, ""Room"""');expect(rows).toContain('"1970-01-01T00:00:01.000Z"');
});

it("only transfers ownership after selecting an enabled admin, reauthenticating and confirming",async () => {
  const user=userEvent.setup();
  candidates.mockReturnValueOnce([{data:{users:[]}},vi.fn()]);
  const list=[{id:"owner",displayName:"Owner",role:"ADMIN",isOwner:true,disabled:false},{id:"next",displayName:"Iris",role:"ADMIN",isOwner:false,disabled:false},{id:"blocked",displayName:"Disabled admin",role:"ADMIN",isOwner:false,disabled:true}];
  candidates.mockReset(); candidates.mockReturnValue([{data:{users:list}},vi.fn()]);
  try {
    render(<MyAccountPage auth={auth}/>);
    expect(screen.queryByRole("option",{name:"Disabled admin"})).toBeNull();
    await user.selectOptions(screen.getByLabelText("New owner"),"next");
    await user.type(screen.getByLabelText("Your current password"),"verified password");
    await user.click(screen.getByRole("button",{name:"Transfer ownership"}));
    expect(mutation).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button",{name:"Confirm transfer"}));
    expect(mutation).toHaveBeenCalledWith(expect.stringContaining("transferOwnership"),{recipientId:"next", currentPassword:"verified password"});
    expect(await screen.findByText("Ownership transferred to Iris.")).toBeVisible();
  } finally { candidates.mockReturnValue([{data:{users:[]}},vi.fn()]); }
});
it("separates server-wide revocation from a single browser refresh",async () => {
  const user=userEvent.setup();
  candidates.mockReturnValue([{data:{users:[{id:"owner",role:"ADMIN",isOwner:true,disabled:false}],serverSigningKeyStatus:{fingerprint:"d34db33f0123",updatedAtMs:1000}}},vi.fn()]);
  try {
    render(<MyAccountPage auth={auth}/>);
    expect(screen.getByText("d34db33f0123")).toBeVisible();
    await user.type(screen.getByLabelText("Owner password for key rotation"),"owner password");
    await user.click(screen.getByRole("button",{name:"Rotate key and sign everyone out"}));expect(mutation).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button",{name:"Confirm server-wide sign out"}));
    expect(mutation).toHaveBeenCalledWith(expect.stringContaining("rotateServerCredentials"),{currentPassword:"owner password"});
    expect(rotate).not.toHaveBeenCalled();
  } finally { candidates.mockReturnValue([{data:{users:[]}},vi.fn()]); }
});
