import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { BrowseNavigationSupport, arrowLeavesField, findFingerprint, focusFingerprint, TELEVISION_LONG_PRESS_MS } from "./navigation";
import { televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";
import { formatSeekDelta, introChapterAt, plainPlaybackError, televisionAudioLabel, televisionSeekStep, televisionSubtitleLabel } from "./tv-playback";
import { TelevisionKeyboard } from "./tv-keyboard";
import { channelStep } from "./live-guide";

const TV = "Mozilla/5.0 (Linux; Android 12) AppleWebKit/537.36 Chrome/120.0 Safari/537.36 Android TV";
function place(element: HTMLElement, left: number, top: number, width = 100, height = 60) {
  vi.spyOn(element, "getBoundingClientRect").mockReturnValue({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON: () => ({}) });
}
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); delete document.documentElement.dataset.voltBackHandled; });

function Where() { return <output data-testid="where">{useLocation().pathname}</output>; }

describe("TV cards", () => {
  it("plays the resume point first, then next up, then the title", () => {
    expect(televisionPlayTarget({ playableRef: "movie:1", resumeEntry: { playableRef: "episode:4", resumable: true }, nextUpEntry: { playableRef: "episode:5" } }))
      .toEqual({ playableRef: "episode:4", resume: true });
    expect(televisionPlayTarget({ playableRef: "series:1", resumeEntry: null, nextUpEntry: { playableRef: "episode:1" } }))
      .toEqual({ playableRef: "episode:1", resume: false });
    expect(televisionPlayTarget({ playableRef: null })).toBeNull();
    expect(televisionPlayAttributes(null)).toEqual({});
    expect(televisionPlayAttributes({ playableRef: "movie:1", resume: false })).toEqual({ "data-tv-play": "movie:1", "data-tv-resume": "false" });
  });

  it("plays a card on OK and opens its details on a long press", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(TV);
    vi.useFakeTimers();
    const details = vi.fn();
    render(<MemoryRouter initialEntries={["/player"]}><BrowseNavigationSupport /><Where />
      <Routes><Route path="*" element={<main id="browse-content">
        <a href="/player/a" data-tv-play="movie:1" data-tv-resume="true" onClick={event => { event.preventDefault(); details(); }}>Card</a>
      </main>} /></Routes></MemoryRouter>);
    const card = screen.getByText("Card");
    card.focus();
    fireEvent.keyDown(card, { key: "Enter" });
    vi.advanceTimersByTime(TELEVISION_LONG_PRESS_MS + 10);
    expect(details).toHaveBeenCalledTimes(1);
    fireEvent.keyUp(card, { key: "Enter" });
    expect(screen.getByTestId("where")).toHaveTextContent("/player");
    fireEvent.keyDown(card, { key: "Enter" });
    fireEvent.keyUp(card, { key: "Enter" });
    expect(screen.getByTestId("where")).toHaveTextContent("/player/watch/movie%3A1");
    expect(details).toHaveBeenCalledTimes(1);
  });
});

describe("TV menu and Back", () => {
  function Shell() {
    return <div>
      <aside className="sidebar"><nav className="nav-list"><a href="/player" aria-current="page">Home</a><a href="/player/browse/movies">Movies</a></nav></aside>
      <main id="browse-content"><button>Resume</button><button>Card</button></main>
    </div>;
  }

  it("opens the menu on Home with Back, and Right closes it to the same card", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(TV);
    render(<MemoryRouter initialEntries={["/player"]}><BrowseNavigationSupport /><Shell /></MemoryRouter>);
    const home = screen.getByText("Home"), movies = screen.getByText("Movies"), card = screen.getByText("Card"), resume = screen.getByText("Resume");
    place(home, 0, 100, 60, 60); place(movies, 0, 200, 60, 60); place(resume, 200, 100); place(card, 400, 100);
    card.focus();
    fireEvent.keyDown(card, { key: "Escape" });
    expect(home).toHaveFocus();
    expect(document.documentElement.dataset.voltBackHandled).toBe("true");
    fireEvent.keyDown(home, { key: "ArrowRight" });
    expect(card).toHaveFocus();
  });

  it("lets the host offer to exit when Back is pressed in the Home menu", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(TV);
    render(<MemoryRouter initialEntries={["/player"]}><BrowseNavigationSupport /><Shell /></MemoryRouter>);
    const home = screen.getByText("Home");
    place(home, 0, 100, 60, 60);
    home.focus();
    expect(fireEvent.keyDown(home, { key: "Escape" })).toBe(true);
    expect(document.documentElement.dataset.voltBackHandled).toBeUndefined();
  });

  it("toggles a switch with OK", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(TV);
    function Toggle() { const [on, setOn] = useState(false); return <label>Autoplay<input role="switch" type="checkbox" checked={on} onChange={event => setOn(event.currentTarget.checked)} /></label>; }
    render(<MemoryRouter initialEntries={["/player/settings"]}><BrowseNavigationSupport /><Toggle /></MemoryRouter>);
    const toggle = screen.getByRole("switch");
    toggle.focus();
    fireEvent.keyDown(toggle, { key: "Enter" });
    expect(toggle).toBeChecked();
  });

  it("lets arrows leave form fields at their edges", () => {
    const input = document.createElement("input");
    input.value = "abc"; document.body.append(input);
    input.setSelectionRange(1, 1);
    expect(arrowLeavesField(input, "ArrowDown")).toBe(true);
    expect(arrowLeavesField(input, "ArrowLeft")).toBe(false);
    input.setSelectionRange(3, 3);
    expect(arrowLeavesField(input, "ArrowRight")).toBe(true);
    const range = Object.assign(document.createElement("input"), { type: "range" });
    expect(arrowLeavesField(range, "ArrowLeft")).toBe(false);
    expect(arrowLeavesField(range, "ArrowUp")).toBe(true);
    expect(arrowLeavesField(document.createElement("textarea"), "ArrowDown")).toBe(false);
    input.remove();
  });

  it("finds the same control again after a re-render", () => {
    document.body.innerHTML = '<a href="/x">One</a><a href="/x">One</a><button aria-label="Play">▶</button>';
    const second = document.querySelectorAll("a")[1] as HTMLElement;
    const fingerprint = focusFingerprint(second);
    document.body.innerHTML = '<a href="/x">One</a><a href="/x">One</a><button aria-label="Play">▶</button>';
    expect(findFingerprint(fingerprint)).toBe(document.querySelectorAll("a")[1]);
    document.body.innerHTML = "";
  });
});

describe("TV playback helpers", () => {
  it("speeds up a held seek", () => {
    expect(televisionSeekStep(0)).toBe(10_000);
    expect(televisionSeekStep(6)).toBe(30_000);
    expect(televisionSeekStep(20)).toBe(60_000);
    expect(formatSeekDelta(300_000)).toBe("+5:00");
    expect(formatSeekDelta(-10_000)).toBe("−0:10");
  });

  it("offers Skip intro only inside an intro chapter", () => {
    const chapters = [{ title: "Intro", startPositionMs: 0, endPositionMs: 60_000 }, { title: "Chapter 1", startPositionMs: 60_000, endPositionMs: null }];
    expect(introChapterAt(chapters, 5_000)?.title).toBe("Intro");
    expect(introChapterAt(chapters, 70_000)).toBeNull();
  });

  it("names tracks in plain words and keeps codecs out", () => {
    const audio = televisionAudioLabel({ streamIndex: 1, codec: "aac", language: "eng", channels: 6, bitrateBps: null, sampleRateHz: null, bitDepth: null, channelLayout: null, isDefault: true, title: null }, 0);
    expect(audio).toEqual({ name: "English", detail: "Surround" });
    const sdh = televisionSubtitleLabel({ streamIndex: 3, codec: "subrip", language: "eng", isDefault: false, isForced: false, isSdh: true, title: null, deliveryKind: "EXTERNAL", status: "READY", requiresTranscode: false, deliveryUrl: null }, 0);
    expect(sdh).toEqual({ name: "English", detail: "For the deaf and hard of hearing" });
    expect(plainPlaybackError("NetworkError when attempting to fetch resource")).toBe("The connection to your server dropped.");
  });

  it("changes channel with CH keys", () => {
    expect(channelStep("ChannelUp")).toBe(1);
    expect(channelStep("ChannelDown")).toBe(-1);
    expect(channelStep("ArrowUp")).toBe(0);
  });
});

describe("TV search keyboard", () => {
  it("types, deletes and clears", () => {
    function Search() { const [value, setValue] = useState(""); return <><TelevisionKeyboard value={value} onChange={setValue} /><output>{value}</output></>; }
    render(<Search />);
    fireEvent.click(screen.getByRole("button", { name: "H" }));
    fireEvent.click(screen.getByRole("button", { name: "A" }));
    fireEvent.click(screen.getByRole("button", { name: "Space" }));
    expect(screen.getByRole("status")).toHaveTextContent("ha");
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "A" }), { key: "r" });
    expect(screen.getByRole("status")).toHaveTextContent("har");
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(screen.getByRole("status")).toHaveTextContent("");
  });
});
