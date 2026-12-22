import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installCardRemote } from "./card-remote";
import { installRemoteInput } from "./remote-input";

let cleanup: () => void;
let primary: HTMLButtonElement;
let details: HTMLButtonElement;
const play = vi.fn();
const open = vi.fn();
function key(type: string, repeat = false, legacy = false) {
  return document.activeElement!.dispatchEvent(new KeyboardEvent(type, {
    key: legacy ? "Unidentified" : "Enter", keyCode: legacy ? 13 : 0, repeat, bubbles: true, cancelable: true,
  }));
}
beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  document.body.innerHTML = '<article data-browse-card><button data-browse-primary>Play</button><button data-browse-details>Details</button></article>';
  primary = document.querySelector("[data-browse-primary]")!;
  details = document.querySelector("[data-browse-details]")!;
  primary.addEventListener("click", play);
  details.addEventListener("click", open);
  const remote = installRemoteInput();
  const cards = installCardRemote();
  cleanup = () => { cards(); remote(); };
  primary.focus();
});
afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it.each([false, true])("plays exactly once on a short OK including native activation (legacy=%s)", legacy => {
  expect(key("keydown", false, legacy)).toBe(false);
  primary.click();
  expect(play).not.toHaveBeenCalled();
  vi.advanceTimersByTime(160);
  expect(key("keyup", false, legacy)).toBe(false);
  primary.click();
  expect(play).toHaveBeenCalledOnce();
  expect(open).not.toHaveBeenCalled();
  vi.advanceTimersByTime(700);
  expect(open).not.toHaveBeenCalled();
});

it("opens Details once on hold and consumes repeats and key release on the destination", () => {
  const destinationAction = document.createElement("button");
  document.body.append(destinationAction);
  const activated = vi.fn();
  destinationAction.onclick = activated;
  details.addEventListener("click", () => {
    expect(document.activeElement).toBe(primary);
    primary.closest("article")!.remove();
    destinationAction.focus();
  });
  key("keydown");
  vi.advanceTimersByTime(495);
  key("keydown", true);
  expect(open).not.toHaveBeenCalled();
  vi.advanceTimersByTime(10);
  expect(open).toHaveBeenCalledOnce();
  expect(key("keydown", true)).toBe(false);
  expect(key("keyup")).toBe(false);
  destinationAction.click();
  expect(activated).not.toHaveBeenCalled();
  expect(play).not.toHaveBeenCalled();
  expect(key("keydown")).toBe(true);
  destinationAction.click();
  expect(activated).toHaveBeenCalledOnce();
});

it("uses the original down timestamp when a busy WebView delivers held events together", () => {
  function recorded(type: string, stamp: number) {
    const event = new KeyboardEvent(type, { key: "Enter", bubbles: true, cancelable: true });
    Object.defineProperty(event, "timeStamp", { value: stamp });
    primary.dispatchEvent(event);
  }
  recorded("keydown", 1500);
  recorded("keydown", 1900);
  recorded("keyup", 2050);
  expect(open).toHaveBeenCalledOnce();
  expect(play).not.toHaveBeenCalled();
});

it("opens Details with the Info key of a Samsung remote", () => {
  primary.dispatchEvent(new KeyboardEvent("keydown", { key: "Unidentified", keyCode: 457, bubbles: true, cancelable: true }));
  expect(open).toHaveBeenCalledOnce();
  expect(play).not.toHaveBeenCalled();
});

it("leaves pointer, focused Details and ordinary desktop controls functional", () => {
  details.focus();
  expect(key("keydown")).toBe(true);
  details.click();
  expect(open).toHaveBeenCalledOnce();
  primary.focus();
  key("keydown");
  primary.dispatchEvent(new Event("pointerdown", { bubbles: true }));
  primary.click();
  expect(play).toHaveBeenCalledOnce();
  primary.removeAttribute("data-browse-primary");
  expect(key("keydown")).toBe(true);
  expect(key("keyup")).toBe(true);
  vi.advanceTimersByTime(700);
  expect(open).toHaveBeenCalledOnce();
});
