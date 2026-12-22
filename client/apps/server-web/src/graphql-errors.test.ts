import { afterEach, expect, it, vi } from "vitest";

import { createVoltGraphqlClient, expectGraphqlResult } from "./graphql";

afterEach(() => vi.unstubAllGlobals());

it("gives pages the server's own words, without a technical prefix", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(
    JSON.stringify({ errors: [{ message: "Cannot reach the tuner." }] }),
    { headers: { "content-type": "application/json" } },
  )));
  const client = createVoltGraphqlClient("http://127.0.0.1:7070", "token");
  await expect(expectGraphqlResult(client.query("{ liveTvSettings }", {}).toPromise())).rejects.toThrow(/^Cannot reach the tuner\.$/);
});
