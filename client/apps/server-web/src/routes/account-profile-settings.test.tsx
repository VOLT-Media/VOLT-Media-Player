import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mutation = vi.fn();
vi.mock("../session", () => ({ useSessionClient: () => ({ mutation: (q: string, v: unknown) => ({ toPromise: () => mutation(q, v) }) }) }));
vi.mock("../invalidation", () => ({ useInvalidation: () => ({ invalidate: vi.fn() }) }));
import { AccountProfileSettings } from "./account-profile-settings";
afterEach(cleanup);
beforeEach(() => { mutation.mockReset(); mutation.mockResolvedValue({ data: { setAccountProfile: { ageGroup: "KID", pinEnabled: true } } }); });

it("saves age limits without removing an existing PIN", async () => {
  const user = userEvent.setup();
  render(<AccountProfileSettings userId="kid" profile={{ageGroup:"ADULT",pinEnabled:true}} admin={false} editable />);
  expect(within(screen.getByLabelText("Age group")).getAllByRole("option").map(o => o.textContent)).toEqual(["Adult","Older Teen","Younger Teen","Kid"]);
  await user.selectOptions(screen.getByLabelText("Age group"), "KID");
  expect(screen.getByText(/U and PG titles/)).toBeInTheDocument();
  await user.click(screen.getByRole("button",{name:"Save account settings"}));
  expect(mutation).toHaveBeenCalledWith(expect.any(String),{input:{userId:"kid",ageGroup:"KID"}});
});
it("validates and confirms a PIN, then clears its inputs after saving", async () => {
  const user = userEvent.setup();
  render(<AccountProfileSettings userId="kid" admin={false} editable />);
  await user.type(screen.getByLabelText("Account PIN (optional)"),"2468");
  await user.type(screen.getByLabelText("Confirm PIN"),"0000");
  await user.click(screen.getByRole("button",{name:"Save account settings"}));
  expect(await screen.findByRole("alert")).toHaveTextContent("do not match"); expect(mutation).not.toHaveBeenCalled();
  await user.clear(screen.getByLabelText("Confirm PIN"));await user.type(screen.getByLabelText("Confirm PIN"),"2468");
  await user.click(screen.getByRole("button",{name:"Save account settings"}));
  expect(mutation).toHaveBeenCalledWith(expect.any(String),{input:{userId:"kid",ageGroup:"ADULT",newPin:"2468"}});
  expect(await screen.findByRole("status")).toHaveTextContent("saved");
  expect(screen.getByLabelText("Account PIN (optional)")).toHaveValue("");
});
it("still says it saved once the refreshed account shows the new PIN", async () => {
  const user = userEvent.setup();
  const view = render(<AccountProfileSettings userId="kid" profile={{ageGroup:"ADULT",pinEnabled:false}} admin={false} editable />);
  await user.type(screen.getByLabelText("Account PIN (optional)"),"2468");
  await user.type(screen.getByLabelText("Confirm PIN"),"2468");
  await user.click(screen.getByRole("button",{name:"Save account settings"}));
  view.rerender(<AccountProfileSettings userId="kid" profile={{ageGroup:"ADULT",pinEnabled:true}} admin={false} editable />);
  expect(await screen.findByRole("status")).toHaveTextContent("saved");
  view.rerender(<AccountProfileSettings userId="other" profile={{ageGroup:"ADULT",pinEnabled:true}} admin={false} editable />);
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});
it("removes a PIN only when explicitly selected and keeps admins Adult", async () => {
  const user=userEvent.setup();render(<AccountProfileSettings userId="admin" profile={{ageGroup:"ADULT",pinEnabled:true}} admin editable />);
  expect(screen.getByLabelText("Age group")).toBeDisabled();
  await user.click(screen.getByLabelText("Remove account PIN"));await user.click(screen.getByRole("button",{name:"Save account settings"}));
  expect(mutation).toHaveBeenCalledWith(expect.any(String),{input:{userId:"admin",ageGroup:"ADULT",removePin:true}});
});
it("does not offer editing controls without permission", () => {
  render(<AccountProfileSettings userId="owner" admin editable={false} />);
  expect(screen.queryByRole("button",{name:"Save account settings"})).not.toBeInTheDocument();
  expect(screen.getByLabelText("Age group")).toBeDisabled();
});
it("requires confirmation and shows a generated PIN once", async () => {
  const user=userEvent.setup();
  render(<AccountProfileSettings userId="kid" profile={{ageGroup:"KID",pinEnabled:true}} admin={false} editable />);
  await user.click(screen.getByRole("button",{name:"Generate new PIN"}));
  expect(mutation).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button",{name:"Confirm PIN reset"}));
  const value=mutation.mock.calls[0]![1].input.newPin;
  expect(value).toMatch(/^\d{6}$/);
  expect(await screen.findByText(value)).toBeVisible();
  await user.click(screen.getByRole("button",{name:"Dismiss PIN"}));
  expect(screen.queryByText(value)).toBeNull();
});

it("saves the UK certification and unrated preference independently", async () => {
  const user = userEvent.setup();
  render(<AccountProfileSettings userId="viewer" profile={{ageGroup:"KID",maxUkAge:8,hideUnrated:true,pinEnabled:false}} admin={false} editable />);
  await user.selectOptions(screen.getByLabelText("Maximum UK certification"), "12");
  await user.click(screen.getByLabelText("Hide unrated titles"));
  await user.click(screen.getByRole("button", {name:"Save account settings"}));
  expect(mutation).toHaveBeenCalledWith(expect.any(String), {input:{userId:"viewer",ageGroup:"KID",maxUkAge:12,hideUnrated:false}});
});