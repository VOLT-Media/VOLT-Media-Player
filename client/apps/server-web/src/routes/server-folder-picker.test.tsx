import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServerFolderPicker } from "./server-folder-picker";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("ServerFolderPicker", () => {
  it("navigates server folders and selects a path without submitting the library", async () => {
    const root = "D:\\";
    const folder = root + "Movies & TV";
    const fetchMock = vi.fn(async (url: string) => ({
      ok: true,
      json: async () => url === "/Environment/Drives"
        ? [{ Name: root, Path: root }]
        : new URL(url, "http://volt.test").searchParams.get("path") === root
          ? [{ Name: "Movies & TV", Path: folder }]
          : [],
    }));
    vi.stubGlobal("fetch", fetchMock);
    const onSelect = vi.fn();
    const onSubmit = vi.fn((event) => event.preventDefault());
    render(<form onSubmit={onSubmit}><ServerFolderPicker accessToken="test-token" onSelect={onSelect} onClose={vi.fn()} /></form>);

    fireEvent.click(await screen.findByRole("button", { name: root }));
    fireEvent.click(await screen.findByRole("button", { name: "Movies & TV" }));
    await screen.findByText("No subfolders found.");
    fireEvent.click(screen.getByRole("button", { name: "Use this folder" }));

    expect(onSelect).toHaveBeenCalledWith(folder);
    expect(onSubmit).not.toHaveBeenCalled();
    const [url, options] = fetchMock.mock.calls[2] as unknown as [string, RequestInit];
    const params = new URL(url, "http://volt.test").searchParams;
    expect(params.get("path")).toBe(folder);
    expect(params.get("includeDirectories")).toBe("true");
    expect(params.get("includeFiles")).toBe("false");
    expect(options.headers).toEqual({ Authorization: "Bearer test-token" });

    fireEvent.click(screen.getByRole("button", { name: "Up one level" }));
    await screen.findByRole("button", { name: "Movies & TV" });
  });

  it("shows permission errors and does not allow selecting an inaccessible folder", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 403 })));
    render(<ServerFolderPicker accessToken={null} onSelect={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("permission");
    expect(screen.getByRole("button", { name: "Use this folder" })).toBeDisabled();
  });
});
