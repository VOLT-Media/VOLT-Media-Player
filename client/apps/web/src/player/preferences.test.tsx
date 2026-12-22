import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "../runtime/module";
import {
  DEFAULT_PREFERENCES, parsePreferences, resetPlayerPreferences, trackPreferences, usePlayerPreferences,
  usePlayerPreferencesSync, withSubtitleOffset,
} from "./preferences";

const runtimeFor = (id: string) => ({
  authSnapshot: () => ({ access_token: "token-" + id, viewer: { profile: { id } } }),
}) as unknown as VoltRuntimeLike;
const reply = (data: unknown) => new Response(JSON.stringify({ data }), { status: 200 });

describe("player preferences", () => {
  beforeEach(() => { localStorage.clear(); resetPlayerPreferences(); });
  afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

  it("falls back to the default for anything it does not recognise", () => {
    expect(parsePreferences({
      subtitleSize: "enormous", subtitleColor: "yellow", audioLanguage: "<b>", subtitleLanguage: "fr",
      subtitleOffsets: "{broken", extra: 1,
    })).toEqual({ ...DEFAULT_PREFERENCES, subtitleColor: "yellow", subtitleLanguage: "fr" });
  });

  it("limits a timing fix, forgets a zero, and keeps the most recent hundred", () => {
    expect(withSubtitleOffset({}, "a:1", 90_000)).toEqual({ "a:1": 60_000 });
    expect(withSubtitleOffset({ "a:1": 500 }, "a:1", 0)).toEqual({});
    let offsets: Record<string, number> = {};
    for (let file = 0; file < 101; file++) offsets = withSubtitleOffset(offsets, `f${file}:1`, 100);
    expect(Object.keys(offsets)).toHaveLength(100);
    expect(offsets["f0:1"]).toBeUndefined();
  });

  it("saves one person's choice at once, and only once to the server", async () => {
    vi.useFakeTimers();
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () => reply({ saveDisplayPreferences: {} }));
    const { result } = renderHook(() => usePlayerPreferences(runtimeFor("ann")));
    act(() => { result.current[1]({ subtitleSize: "large" }); result.current[1]({ subtitleColor: "cyan" }); });
    expect(result.current[0]).toMatchObject({ subtitleSize: "large", subtitleColor: "cyan" });
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(fetch).toHaveBeenCalledOnce();
    const request = fetch.mock.calls[0][1]!;
    expect(new Headers(request.headers).get("Authorization")).toBe("Bearer token-ann");
    expect(JSON.parse(String(request.body)).variables.input.customPrefs).toEqual([
      { key: "subtitleSize", value: "large" }, { key: "subtitleColor", value: "cyan" },
    ]);
    resetPlayerPreferences();
    expect(renderHook(() => usePlayerPreferences(runtimeFor("ann"))).result.current[0].subtitleSize).toBe("large");
    expect(renderHook(() => usePlayerPreferences(runtimeFor("bob"))).result.current[0].subtitleSize).toBe("medium");
  });

  it("sends a choice again with the next one when the server could not be reached", async () => {
    vi.useFakeTimers();
    const fetch = vi.spyOn(globalThis, "fetch").mockRejectedValueOnce(new Error("offline"))
      .mockImplementation(async () => reply({ saveDisplayPreferences: {} }));
    const { result } = renderHook(() => usePlayerPreferences(runtimeFor("ann")));
    act(() => result.current[1]({ subtitleSize: "huge" }));
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    act(() => result.current[1]({ skipIntros: "always" }));
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(JSON.parse(String(fetch.mock.calls[1][1]!.body)).variables.input.customPrefs).toEqual([
      { key: "subtitleSize", value: "huge" }, { key: "skipIntros", value: "always" },
    ]);
  });

  it("brings in choices made on another device", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => reply({ displayPreferences: { customPrefs: [
      { key: "subtitleMode", value: "foreign" }, { key: "subtitleLanguage", value: "en" }, { key: "subtitleOffsets", value: '{"a:1":250}' },
    ] } }));
    const runtime = runtimeFor("ann");
    expect(trackPreferences(runtime)).toBeNull();
    const { result } = renderHook(() => { usePlayerPreferencesSync(runtime, "token"); return usePlayerPreferences(runtime)[0]; });
    await waitFor(() => expect(result.current.subtitleOffsets).toEqual({ "a:1": 250 }));
    expect(trackPreferences(runtime)).toEqual({ audioLanguage: null, subtitleLanguage: "en", subtitleMode: "foreign" });
  });
});
