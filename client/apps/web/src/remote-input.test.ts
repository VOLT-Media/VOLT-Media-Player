import { afterEach, describe, expect, it, vi } from "vitest";
import { installRemoteInput, usingGamepad } from "./remote-input";

afterEach(() => { document.body.replaceChildren(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });
describe("shared television input", () => {
  it("activates a focused control once for a vendor Select and respects handled actions", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const button = document.createElement("button"); document.body.append(button); button.focus();
    const clicked = vi.fn(); button.addEventListener("click", clicked);
    const stop = installRemoteInput();
    try {
      button.dispatchEvent(new KeyboardEvent("keydown", {key:"Select", bubbles:true, cancelable:true}));
      expect(clicked).toHaveBeenCalledTimes(1);
      button.addEventListener("keydown", event => event.preventDefault(), {once:true});
      button.dispatchEvent(new KeyboardEvent("keydown", {key:"Select", bubbles:true, cancelable:true}));
      expect(clicked).toHaveBeenCalledTimes(1);
    } finally { stop(); }
  });
  it("translates a standard controller into press, repeat and release, and returns control to a pointer", () => {
    const button = document.createElement("button"); document.body.append(button); button.focus();
    const buttons = Array.from({length: 16}, () => ({pressed:false}));
    vi.stubGlobal("navigator", { userAgent: "Desktop", getGamepads: () => [{mapping:"standard", axes:[0,0], buttons}] });
    let frame: FrameRequestCallback = () => {};
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {frame = run; return 1;});
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const events: string[] = [];
    for (const type of ["keydown","keyup"]) button.addEventListener(type, event => {
      const key = event as KeyboardEvent;
      events.push([type, key.key, key.repeat].join(" "));
    });
    const stop = installRemoteInput();
    try {
      buttons[15].pressed = true; frame(10); frame(30); frame(380);
      buttons[15].pressed = false; frame(400);
      expect(events).toEqual(["keydown ArrowRight false","keydown ArrowRight true","keyup ArrowRight false"]);
      expect(usingGamepad()).toBe(true);
      window.dispatchEvent(new Event("pointerdown"));
      expect(usingGamepad()).toBe(false);
    } finally { stop(); }
  });
});
