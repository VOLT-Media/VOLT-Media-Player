import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ServerLinkDialog, checkServer, serverAddress } from "./server-links";

vi.mock("./admin-mutation", () => ({ useAdminMutation: vi.fn() }));
vi.mock("./invalidation", () => ({ useReexecuteOnInvalidation: vi.fn() }));

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; };
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("server addresses", () => {
  it.each([
    ["192.168.1.20", "http://192.168.1.20:7071"],
    ["192.168.1.20:8080", "http://192.168.1.20:8080"],
    ["media-pc", "http://media-pc:7071"],
    ["nas.local", "http://nas.local:7071"],
    ["media.example.com", "https://media.example.com"],
    ["https://media.example.com/admin/users", "https://media.example.com"],
    ["http://10.0.0.2", "http://10.0.0.2"],
  ])("reads %s as %s", (typed, address) => { expect(serverAddress(typed)).toBe(address); });

  it.each(["", "   ", "javascript:alert(1)", "ftp://server", "https://user:pass@server", "http://"])("refuses %j", typed => {
    expect(serverAddress(typed)).toBeNull();
  });
});

it("reports whether a server answers", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce({}).mockRejectedValueOnce(new TypeError("down")));
  expect(await checkServer("http://10.0.0.2:7071")).toBe("online");
  expect(await checkServer("http://10.0.0.2:7071")).toBe("offline");
});

describe("adding a server", () => {
  const links = [{ name: "NAS", url: "http://nas.local:7071" }];
  const show = (save = vi.fn().mockResolvedValue(true), onClose = vi.fn()) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({}));
    render(<ServerLinkDialog links={links} save={save} busy={false} error={null} onClose={onClose} />);
    return { save, onClose };
  };

  it("adds to the servers already saved and names it after its address by default", async () => {
    const user = userEvent.setup();
    const { save, onClose } = show();
    await user.type(screen.getByLabelText("Server address"), "192.168.1.20");
    await user.click(screen.getByRole("button", { name: "Add server" }));
    expect(save).toHaveBeenCalledWith([...links, { name: "192.168.1.20", url: "http://192.168.1.20:7071" }]);
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it("explains a duplicate or unusable address and stays open", async () => {
    const user = userEvent.setup();
    const { save, onClose } = show();
    await user.type(screen.getByLabelText("Server address"), "nas.local");
    await user.click(screen.getByRole("button", { name: "Add server" }));
    expect(screen.getByRole("alert")).toHaveTextContent("already in your list");
    await user.clear(screen.getByLabelText("Server address"));
    await user.type(screen.getByLabelText("Server address"), "ftp://nas");
    await user.click(screen.getByRole("button", { name: "Add server" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Enter an address");
    expect(save).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });
});
