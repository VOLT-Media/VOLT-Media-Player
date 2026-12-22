import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChangeServerButton, initializeTelevisionApp, televisionApp, TelevisionAppSupport } from "./television-app";

const registerKey = vi.fn(), exit = vi.fn();
const back = () => fireEvent.keyDown(document.body, { key: "Escape", keyCode: 10009 });
beforeEach(() => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.5)");
  vi.stubGlobal("tizen", { application: { getCurrentApplication: () => ({ exit }) }, tvinputdevice: { registerKey } });
});
afterEach(() => { cleanup(); sessionStorage.clear(); vi.unstubAllGlobals(); vi.restoreAllMocks(); vi.clearAllMocks(); vi.useRealTimers(); history.replaceState(null, "", "/"); });
function openedBy(app: string) { history.replaceState(null, "", `/player/?tv-app=${app}&a=1`); initializeTelevisionApp(); }

it("changes nothing in an ordinary browser", () => {
  history.replaceState(null, "", "/player/");
  initializeTelevisionApp();
  render(<><TelevisionAppSupport /><ChangeServerButton /></>);
  back();
  expect(document.body.textContent).toBe("");
  expect(registerKey).not.toHaveBeenCalled();
});

it("remembers the app it was opened by, and ignores ones it does not know", () => {
  openedBy("other");
  expect(televisionApp()).toBeNull();
  openedBy("tizen");
  expect(televisionApp()).toBe("tizen");
  expect(location.search).toBe("?a=1");
});

it("asks for every remote key even when the TV refuses one", () => {
  registerKey.mockImplementationOnce(() => { throw new Error("InvalidValuesError"); });
  openedBy("tizen");
  expect(registerKey).toHaveBeenCalledWith("MediaPlayPause");
  expect(registerKey).toHaveBeenCalledWith("Info");
});

it("asks before leaving, and only when nothing else used Back", () => {
  openedBy("tizen");
  render(<TelevisionAppSupport />);
  const page = (event: KeyboardEvent) => event.preventDefault();
  document.addEventListener("keydown", page);
  back();
  expect(screen.queryByText("Exit VOLT?")).toBeNull();
  document.removeEventListener("keydown", page);
  back();
  fireEvent.click(screen.getByText("Stay"));
  expect(screen.queryByText("Exit VOLT?")).toBeNull();
  expect(exit).not.toHaveBeenCalled();
  back();
  fireEvent.click(screen.getByText("Exit"));
  expect(exit).toHaveBeenCalledOnce();
});

it("goes back to the first page to change server, and explains when it cannot", () => {
  vi.useFakeTimers();
  openedBy("webos");
  vi.spyOn(history, "length", "get").mockReturnValue(3);
  const go = vi.spyOn(history, "go").mockImplementation(() => {});
  render(<ChangeServerButton />);
  fireEvent.click(screen.getByText("Use a different server"));
  act(() => { vi.advanceTimersByTime(300); });
  expect(go.mock.calls).toEqual([[-2], [-1]]);
  expect(screen.getByRole("alert").textContent).toContain("Close VOLT");
});

it("pauses the video when the viewer switches to something else", () => {
  openedBy("webos");
  const video = document.body.appendChild(document.createElement("video")), pause = vi.spyOn(video, "pause").mockImplementation(() => {});
  vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  expect(pause).toHaveBeenCalled();
  video.remove();
});
