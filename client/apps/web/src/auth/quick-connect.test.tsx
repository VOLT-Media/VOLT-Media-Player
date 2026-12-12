import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApproveDeviceForm, QuickConnectCard } from "./quick-connect";

const device = { clientDeviceId: "tv-1", name: "Living Room TV", platform: "television" };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe("QuickConnectCard", () => {
  it("shows a code and QR, then signs in once the code is approved", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let approved = false;
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/QuickConnect/Initiate") {
        expect(String((init?.headers as Record<string, string>).authorization)).toContain('DeviceId="tv-1"');
        return json({ Authenticated: false, Secret: "s3cret", Code: "123456" });
      }
      if (url.startsWith("/QuickConnect/Connect")) return json({ Authenticated: approved, Secret: "s3cret", Code: "123456" });
      if (url.endsWith("/graphql")) {
        expect(JSON.parse(String(init?.body)).variables.secret).toBe("s3cret");
        return json({ data: { signInBrowserWithQuickConnect: { viewer: { id: "u" } } } });
      }
      throw new Error(`unexpected ${url}`);
    });
    vi.stubGlobal("fetch", fetchMock);
    const onSignedIn = vi.fn(async () => {});
    render(<QuickConnectCard device={device} onSignedIn={onSignedIn} onUsePassword={() => {}} />);

    expect(await screen.findByLabelText("Sign-in code 123 456")).toBeInTheDocument();
    expect(screen.getByRole("img", { name: /QR code/ }).innerHTML).toContain("<svg");

    await act(async () => { await vi.advanceTimersByTimeAsync(3_100); });
    expect(onSignedIn).not.toHaveBeenCalled();

    approved = true;
    await act(async () => { await vi.advanceTimersByTimeAsync(3_100); });
    await waitFor(() => expect(onSignedIn).toHaveBeenCalledTimes(1));
    expect(window.localStorage.getItem("volt.browser.session_hint")).toBe("1");
  });
});

describe("ApproveDeviceForm", () => {
  it("approves the code with the signed-in user's token", async () => {
    const fetchMock = vi.fn(async () => json(true));
    vi.stubGlobal("fetch", fetchMock);
    render(<ApproveDeviceForm accessToken="token-1" initialCode="123 456" />);
    fireEvent.click(screen.getByRole("button", { name: "Sign in this device" }));
    expect(await screen.findByText(/Approved/)).toBeInTheDocument();
    expect(fetchMock).toHaveBeenCalledWith("/QuickConnect/Authorize?code=123456", expect.objectContaining({
      method: "POST",
      headers: { authorization: "Bearer token-1" },
    }));
  });

  it("explains an unknown code", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 404 })));
    render(<ApproveDeviceForm accessToken="token-1" initialCode="999999" />);
    fireEvent.click(screen.getByRole("button", { name: "Sign in this device" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/not valid or has expired/);
  });
});
