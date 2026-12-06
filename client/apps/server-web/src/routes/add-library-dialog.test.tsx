import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AddLibraryDialog } from "./add-library-dialog";

beforeEach(() => { HTMLDialogElement.prototype.showModal = function () { this.open = true; }; });
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
describe("Add library", () => {
  it("submits the chosen media type and server path once, then closes", async () => {
    const onAdd = vi.fn().mockResolvedValue(undefined); const onClose = vi.fn();
    render(<AddLibraryDialog accessToken={null} onAdd={onAdd} onClose={onClose} />);
    expect(screen.getByLabelText("Library name")).toHaveFocus();
    await userEvent.selectOptions(screen.getByLabelText("Content type"), "tvshows");
    await userEvent.type(screen.getByLabelText("Library name"), "Series");
    await userEvent.type(screen.getByLabelText("Folder on the server"), "P:\\Series");
    await userEvent.click(screen.getByRole("button", { name: "Add library" }));
    expect(onAdd).toHaveBeenCalledExactlyOnceWith({ name: "Series", path: "P:\\Series", collectionType: "tvshows" });
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  });
  it("retains the form and explains a server rejection", async () => {
    const onClose = vi.fn();
    render(<AddLibraryDialog accessToken={null} onAdd={async () => { throw new Error("Folder does not exist"); }} onClose={onClose} />);
    fireEvent.change(screen.getByLabelText("Library name"), { target: { value: "Movies" } });
    fireEvent.change(screen.getByLabelText("Folder on the server"), { target: { value: "P:\\Missing" } });
    await userEvent.click(screen.getByRole("button", { name: "Add library" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Folder does not exist");
    expect(screen.getByLabelText("Folder on the server")).toHaveValue("P:\\Missing");
    expect(onClose).not.toHaveBeenCalled();
  });
  it("fills the library path from the server folder picker and submits it", async () => {
    const onAdd = vi.fn().mockResolvedValue(undefined);
    const root = "D:\\";
    const path = root + "Family videos";
    vi.stubGlobal("fetch", vi.fn(async (url: string) => ({
      ok: true,
      json: async () => url === "/Environment/Drives"
        ? [{ Name: root, Path: root }]
        : new URL(url, "http://volt.test").searchParams.get("path") === root
          ? [{ Name: "Family videos", Path: path }]
          : [],
    })));
    render(<AddLibraryDialog accessToken="test-token" onAdd={onAdd} onClose={vi.fn()} />);

    fireEvent.change(screen.getByLabelText("Library name"), { target: { value: "Family videos" } });
    fireEvent.click(screen.getByRole("button", { name: "Browse server folders" }));
    fireEvent.click(await screen.findByRole("button", { name: root }));
    fireEvent.click(await screen.findByRole("button", { name: "Family videos" }));
    await screen.findByText("No subfolders found.");
    fireEvent.click(screen.getByRole("button", { name: "Use this folder" }));
    expect(screen.getByLabelText("Folder on the server")).toHaveValue(path);
    expect(onAdd).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Add library" }));
    await waitFor(() => expect(onAdd).toHaveBeenCalledWith({
      name: "Family videos", path, collectionType: "movies",
    }));
  });
});
