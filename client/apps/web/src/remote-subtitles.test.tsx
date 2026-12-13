import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RemoteSubtitleSearch } from "./remote-subtitles";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("RemoteSubtitleSearch", () => {
  it("searches, then adds the chosen subtitle", async () => {
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (init?.method === "POST") return new Response(null, { status: 204 });
      expect(url).toBe("/Items/item-1/RemoteSearch/Subtitles/ger");
      return new Response(JSON.stringify([
        { Id: "opensubtitles_ger_srt_-_7", Name: "Movie.2020.1080p", ThreeLetterISOLanguageName: "ger", Format: "srt", IsHashMatch: true, DownloadCount: 1200 },
      ]));
    });
    vi.stubGlobal("fetch", fetchMock);
    const onAdded = vi.fn();
    render(<RemoteSubtitleSearch itemId="item-1" accessToken="t" onAdded={onAdded} />);
    fireEvent.change(screen.getByLabelText("Subtitle language"), { target: { value: "ger" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    const result = await screen.findByRole("button", { name: /Movie\.2020\.1080p/ });
    expect(result).toHaveTextContent("Matches this file");
    fireEvent.click(result);
    await waitFor(() => expect(onAdded).toHaveBeenCalled());
    expect(fetchMock).toHaveBeenLastCalledWith("/Items/item-1/RemoteSearch/Subtitles/opensubtitles_ger_srt_-_7", expect.objectContaining({ method: "POST" }));
    expect(screen.getByRole("status")).toHaveTextContent("Added");
  });

  it("explains when the server has no provider key", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response("not configured", { status: 503 })));
    render(<RemoteSubtitleSearch itemId="item-1" accessToken="t" onAdded={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("VOLT_OPENSUBTITLES_API_KEY");
  });
});
