import { applyLanguage } from "@volt/web-foundation";
import { CombinedError } from "urql";
import { afterEach, expect, it, vi } from "vitest";

import { createVoltGraphqlClient, expectGraphqlResult, graphqlErrorMessage } from "./graphql";

afterEach(() => vi.unstubAllGlobals());

it("gives pages the server's own words, without a technical prefix", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(
    JSON.stringify({ errors: [{ message: "Cannot reach the tuner." }] }),
    { headers: { "content-type": "application/json" } },
  )));
  const client = createVoltGraphqlClient("http://127.0.0.1:7070", "token");
  await expect(expectGraphqlResult(client.query("{ liveTvSettings }", {}).toPromise())).rejects.toThrow(/^Cannot reach the tuner\.$/);
});

it("words refused passwords and sign-ins in the shown language", async () => {
  const refused = (message: string, code?: string) =>
    graphqlErrorMessage(new CombinedError({ graphQLErrors: [{ message, extensions: { code } }] }));
  expect(refused("server words", "PASSWORD_TOO_COMMON")).toBe("That password is easy to guess. Choose a less common one.");
  expect(refused("password must be at least 8 characters", "PASSWORD_TOO_SHORT")).toBe("Passwords need at least 8 characters.");
  expect(refused("invalid username or password", "UNAUTHENTICATED")).toBe("That username and password don't match. Check both and try again.");
  expect(refused("Too many failed sign-in attempts. Try again in a minute.")).toBe("Too many failed sign-in attempts. Try again in a minute.");
  await applyLanguage("de");
  try {
    expect(refused("Too many failed sign-in attempts. Try again in 4 minutes.")).toBe("Zu viele fehlgeschlagene Anmeldeversuche. Versuche es in 4 Minuten noch einmal.");
    expect(refused("Too many wrong passwords. Try again in a minute.")).toBe("Zu viele falsche Passwörter. Versuche es in einer Minute noch einmal.");
    expect(refused("This account is signed in on as many devices as it is allowed. Sign out on another device first, or ask the person who runs the server.", "UNAUTHENTICATED")).toMatch(/^Dieses Konto ist schon/);
  } finally {
    await applyLanguage("en");
  }
});
