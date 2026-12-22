import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_AUTH, type AuthSnapshot } from "@volt/web-foundation";
import { AccountSecurity } from "./account-security";

const auth = {
  ...DEFAULT_AUTH,
  is_authenticated: true,
  viewer: { profile: { id: "u1", username: "sam", display_name: "Sam", role: "user", disabled: false } },
  access_token: "access",
} as unknown as AuthSnapshot;

type Call = { query: string; variables: Record<string, unknown> };
let calls: Call[] = [];
let status = { pinEnabled: false, twoStep: false };
let answers: Record<string, unknown> = {};

const mutations = () => calls.filter(call => call.query.startsWith("mutation"));

describe("account PIN and two-step sign-in", () => {
  beforeEach(() => {
    calls = [];
    status = { pinEnabled: false, twoStep: false };
    answers = {};
    vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
      const call = JSON.parse(String(init.body)) as Call;
      calls.push(call);
      if (call.query.startsWith("query")) {
        return new Response(JSON.stringify({ data: { authenticatorEnabled: status.twoStep, viewer: { profileSettings: { pinEnabled: status.pinEnabled } } } }));
      }
      const name = Object.keys(answers).find(key => call.query.includes(`${key}(`))!;
      return new Response(JSON.stringify(answers[name]));
    }));
  });
  afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

  it("sets a PIN after checking it was typed the same twice", async () => {
    answers = { setMyPin: { data: { setMyPin: { pinEnabled: true } } } };
    const user = userEvent.setup();
    render(<AccountSecurity auth={auth} onSessionsEnded={vi.fn()} />);
    const form = within(await screen.findByRole("form", { name: "Account PIN" }));

    await user.type(form.getByLabelText("Current password"), "a-password");
    await user.type(form.getByLabelText("PIN"), "2468");
    await user.type(form.getByLabelText("Type the PIN again"), "2469");
    await user.click(form.getByRole("button", { name: "Set PIN" }));
    expect(form.getByRole("alert")).toHaveTextContent("The PINs don't match.");
    expect(mutations()).toHaveLength(0);

    await user.clear(form.getByLabelText("Type the PIN again"));
    await user.type(form.getByLabelText("Type the PIN again"), "2468");
    await user.click(form.getByRole("button", { name: "Set PIN" }));
    expect(await form.findByRole("status")).toHaveTextContent("PIN saved.");
    expect(mutations()[0]!.variables).toEqual({ currentPassword: "a-password", newPin: "2468" });
    expect(form.getByRole("button", { name: "Change PIN" })).toBeInTheDocument();
    expect(form.getByLabelText("Current password")).toHaveValue("");
  });

  it("removes a PIN with the password alone", async () => {
    status.pinEnabled = true;
    answers = { setMyPin: { data: { setMyPin: { pinEnabled: false } } } };
    const user = userEvent.setup();
    render(<AccountSecurity auth={auth} onSessionsEnded={vi.fn()} />);
    const form = within(await screen.findByRole("form", { name: "Account PIN" }));
    await user.click(form.getByRole("button", { name: "Remove PIN" }));
    expect(form.getByRole("alert")).toHaveTextContent("Enter your current password.");
    await user.type(form.getByLabelText("Current password"), "a-password");
    await user.click(form.getByRole("button", { name: "Remove PIN" }));
    expect(await form.findByRole("status")).toHaveTextContent("PIN removed.");
    expect(mutations()[0]!.variables).toEqual({ currentPassword: "a-password", newPin: null });
  });

  it("turns two-step sign-in on only once the recovery codes are saved", async () => {
    answers = {
      beginAuthenticator: { data: { beginAuthenticator: { secret: "ABCDEFGH", recoveryCodes: ["ONE-CODE", "TWO-CODE"] } } },
      confirmAuthenticator: { data: { confirmAuthenticator: true } },
    };
    const ended = vi.fn();
    const user = userEvent.setup();
    render(<AccountSecurity auth={auth} onSessionsEnded={ended} />);
    const form = within(await screen.findByRole("form", { name: "Two-step sign-in" }));
    await user.type(form.getByLabelText("Current password"), "a-password");
    await user.click(form.getByRole("button", { name: "Set up two-step sign-in" }));

    expect(await form.findByRole("img", { name: "QR code for your authenticator app" })).toBeInTheDocument();
    expect(form.getByText("ABCD EFGH")).toBeInTheDocument();
    await user.type(form.getByLabelText("Six-digit code"), "123 456");
    await user.click(form.getByRole("button", { name: "Turn on two-step sign-in" }));
    expect(form.getByRole("alert")).toHaveTextContent("Save your recovery codes first");
    await user.click(form.getByLabelText("I saved my recovery codes"));
    await user.click(form.getByRole("button", { name: "Turn on two-step sign-in" }));

    expect(await form.findByRole("button", { name: "Turn off two-step sign-in" })).toBeInTheDocument();
    expect(mutations().at(-1)!.variables).toEqual({ currentPassword: "a-password", code: "123 456" });
    expect(ended).toHaveBeenCalledOnce();
    expect(form.queryByText("ONE-CODE")).toBeNull();
  });

  it("keeps the form and says why when a code is refused", async () => {
    status.twoStep = true;
    answers = { disableAuthenticator: { errors: [{ message: "That code isn't right.", extensions: { code: "TWO_FACTOR_INVALID" } }] } };
    const user = userEvent.setup();
    render(<AccountSecurity auth={auth} onSessionsEnded={vi.fn()} />);
    const form = within(await screen.findByRole("form", { name: "Two-step sign-in" }));
    await user.type(form.getByLabelText("Current password"), "a-password");
    await user.type(form.getByLabelText("Authenticator or recovery code"), "000000");
    await user.click(form.getByRole("button", { name: "Turn off two-step sign-in" }));
    await waitFor(() => expect(form.getByRole("alert")).toHaveTextContent("That code isn't right."));
    expect(form.getByLabelText("Current password")).toHaveValue("a-password");
  });
});
