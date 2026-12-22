import type { ReactNode } from "react";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@volt/web-ui", async (importOriginal) => ({
  rich: (await importOriginal<typeof import("@volt/web-ui")>()).rich,
  EmptyCatalogState: () => null,
  PageSection: ({ children }: { children: ReactNode }) => <section>{children}</section>,
  Panel: ({ children }: { children: ReactNode }) => <section>{children}</section>,
  FullPageMessage: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h1>{title}</h1>
      <p>{body}</p>
    </div>
  ),
}));

const { BROWSER_CLIENT_DEVICE_ID_KEY, ClientAuthorizationProvider } = await import(
  "./client-authorization"
);

type Route = (url: string, init?: RequestInit) => unknown;

function mockServer(route: Route) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const body = route(url, init);
    if (body instanceof Response) return body;
    return new Response(JSON.stringify(body), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function graphqlOperation(init?: RequestInit): string {
  return JSON.parse(String(init?.body ?? "{}")).query ?? "";
}

beforeEach(() => {
  window.localStorage.clear();
  window.localStorage.setItem(BROWSER_CLIENT_DEVICE_ID_KEY, "volt-web-test");
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("ClientAuthorizationProvider", () => {
  it("renders the app once the handshake reports this browser as approved", async () => {
    const fetchMock = mockServer(() => ({
      product: "volt",
      protocol: 1,
      clientAuthorization: "approved",
      ownerSetupRequired: false,
    }));

    render(
      <ClientAuthorizationProvider endpoint="http://volt.test">
        <p>Admin shell</p>
      </ClientAuthorizationProvider>,
    );

    expect(await screen.findByText("Admin shell")).toBeInTheDocument();
    expect(fetchMock.mock.calls[0][0]).toBe(
      "http://volt.test/api/volt/handshake?clientDeviceId=volt-web-test",
    );
  });

  it("shows the pairing code while waiting and continues after approval", async () => {
    let approved = false;
    mockServer((url, init) => {
      if (url.endsWith("clientDeviceId=volt-web-test")) {
        return { product: "volt", protocol: 1, clientAuthorization: "required", ownerSetupRequired: null };
      }
      const query = graphqlOperation(init);
      if (query.includes("requestClientAuthorization")) {
        return {
          data: {
            requestClientAuthorization: {
              state: "PENDING",
              pairingCode: "K7P-4QX",
              clientToken: null,
              pollAfterSeconds: 0,
            },
          },
        };
      }
      return {
        data: {
          clientAuthorizationStatus: {
            state: approved ? "APPROVED" : "PENDING",
            pairingCode: approved ? null : "K7P-4QX",
            clientToken: approved ? "vc_token" : null,
            pollAfterSeconds: approved ? 0 : 3,
          },
        },
      };
    });
    vi.useFakeTimers({ shouldAdvanceTime: true });

    render(
      <ClientAuthorizationProvider endpoint="http://volt.test">
        <p>Admin shell</p>
      </ClientAuthorizationProvider>,
    );

    expect(await screen.findByText("Waiting for approval")).toBeInTheDocument();
    expect(screen.getByLabelText("Pairing code")).toHaveTextContent("K7P-4QX");
    expect(screen.getByText(/volt clients approve K7P-4QX/)).toBeInTheDocument();

    approved = true;
    await vi.advanceTimersByTimeAsync(3_000);
    expect(await screen.findByText("Admin shell")).toBeInTheDocument();
  });

  it("offers to ask again after a denial", async () => {
    const operations: string[] = [];
    mockServer((url, init) => {
      if (url.includes("/api/volt/handshake")) {
        return { product: "volt", protocol: 1, clientAuthorization: "denied", ownerSetupRequired: null };
      }
      operations.push(graphqlOperation(init));
      return {
        data: {
          requestClientAuthorization: {
            state: operations.length === 1 ? "DENIED" : "PENDING",
            pairingCode: operations.length === 1 ? null : "ABC-234",
            clientToken: null,
            pollAfterSeconds: 3,
          },
        },
      };
    });
    const user = userEvent.setup();

    render(
      <ClientAuthorizationProvider endpoint="http://volt.test">
        <p>Admin shell</p>
      </ClientAuthorizationProvider>,
    );

    expect(await screen.findByText("Request denied")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Request access again" }));
    expect(await screen.findByText("Waiting for approval")).toBeInTheDocument();
    expect(screen.getByLabelText("Pairing code")).toHaveTextContent("ABC-234");
  });

  it("explains when the address is not a Volt server", async () => {
    mockServer(() => ({ hello: "world" }));

    render(
      <ClientAuthorizationProvider endpoint="http://volt.test">
        <p>Admin shell</p>
      </ClientAuthorizationProvider>,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent("This address is not a Volt server.");
  });
});
