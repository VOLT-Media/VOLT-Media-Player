import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";

import { SessionProvider } from "../session";
import { SignInPage } from "./sign-in-page";

vi.mock("../client-authorization", () => ({
  browserClientDevice: () => ({ clientDeviceId: "browser", name: "Browser", platform: "web" }),
  useClientAuthorization: () => ({ recheck: vi.fn() }),
}));

// Its request is refused by urql's development build. Nothing here is about it.
vi.mock("@volt/web-ui", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@volt/web-ui")>()),
  SingleSignOnButton: () => null,
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function openPage(firstRun: boolean, refusal: { message: string; extensions?: { code: string } }) {
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init: RequestInit) => {
    const body = String(init.body);
    if (body.includes("LoadOwnerBootstrapStatus")) {
      return Response.json({ data: { ownerBootstrapStatus: { allowed: firstRun }, serverIdentity: { ownerSetupRequired: firstRun } } });
    }
    if (body.includes("LoadAuthProviders")) return Response.json({ data: { authProviders: ["LOCAL_PASSWORD"] } });
    return Response.json({ data: null, errors: [refusal] });
  }));
  render(<MemoryRouter><SessionProvider><SignInPage /></SessionProvider></MemoryRouter>);
}

it("says that the first owner's password is too easy, and lets them pick another", async () => {
  const user = userEvent.setup();
  openPage(true, { message: "server words", extensions: { code: "PASSWORD_TOO_COMMON" } });
  await user.type(await screen.findByLabelText("Username"), "olga");
  await user.type(screen.getByLabelText("Display name"), "Olga");
  await user.type(screen.getByLabelText("Password"), "password1");
  await user.type(screen.getByLabelText("Confirm password"), "password1");
  await user.click(screen.getByRole("button", { name: "Create owner" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("That password is easy to guess. Choose a less common one.");
  expect(screen.getByRole("button", { name: "Create owner" })).toBeEnabled();
});

it("says how long to wait after too many wrong passwords, without asking for a PIN", async () => {
  const user = userEvent.setup();
  openPage(false, { message: "Too many failed sign-in attempts. Try again in 4 minutes." });
  await user.type(await screen.findByLabelText("Username"), "olga");
  await user.type(screen.getByLabelText("Password"), "a-wrong-password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Too many failed sign-in attempts. Try again in 4 minutes.");
  expect(screen.queryByLabelText("Account PIN")).not.toBeInTheDocument();
  expect(screen.queryByLabelText("New password")).not.toBeInTheDocument();
});
