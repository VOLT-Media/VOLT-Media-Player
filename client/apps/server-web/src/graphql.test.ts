import { beforeEach, describe, expect, it, vi } from "vitest";

const createClientMock = vi.fn();
const fetchExchange = Symbol("fetch");
const errorExchange = Symbol("errors");

vi.mock("urql", () => ({
  CombinedError: class CombinedError extends Error {},
  createClient: createClientMock,
  fetchExchange,
  mapExchange: () => errorExchange,
}));

describe("createVoltGraphqlClient", () => {
  beforeEach(() => {
    createClientMock.mockReset();
    createClientMock.mockReturnValue({ kind: "client" });
  });

  it("builds the admin client without cacheExchange", async () => {
    const { createVoltGraphqlClient } = await import("./graphql");

    createVoltGraphqlClient("http://volt.test", "token-123");

    expect(createClientMock).toHaveBeenCalledTimes(1);
    const options = createClientMock.mock.calls[0]?.[0] as {
      exchanges: unknown[];
      preferGetMethod: boolean;
      url: string;
      fetchOptions: () => {
        method: string;
        credentials: string;
        headers: Record<string, string>;
      };
    };

    expect(options.url).toBe("http://volt.test/graphql");
    expect(options.exchanges).toEqual([errorExchange, fetchExchange]);
    expect(options.preferGetMethod).toBe(false);
    expect(options.fetchOptions()).toEqual({
      method: "POST",
      credentials: "include",
      headers: {
        authorization: "Bearer token-123",
      },
    });
  });
});
