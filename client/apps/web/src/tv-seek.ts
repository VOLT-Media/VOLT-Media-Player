import { useEffect, useRef, useState } from "react";

/** A remote gesture has one local preview and at most one decoder seek in flight. */
export function useTvSeek(key: string, seekTo: (target: number) => Promise<unknown>, onError: (message: string) => void) {
  const [preview, setPreview] = useState<number | null>(null);
  const gesture = useRef({
    target: null as number | null, pending: null as number | null, queued: null as number | null,
    timer: 0, generation: 0, repeats: 0, direction: 0,
  });
  const state = gesture.current;
  useEffect(() => {
    setPreview(null);
    return () => {
      window.clearTimeout(state.timer);
      state.generation++;
      state.pending = state.target = state.queued = null;
      state.direction = state.repeats = 0;
    };
  }, [key, state]);

  async function drain(target: number) {
    const generation = state.generation;
    state.pending = target;
    try {
      await seekTo(target);
    } catch (error) {
      if (generation === state.generation) onError(String(error));
    } finally {
      if (generation === state.generation) {
        state.pending = null;
        const next = state.queued;
        state.queued = null;
        if (next !== null && next !== target) void drain(next);
        else if (state.target === null) setPreview(null);
      }
    }
  }
  function commit() {
    window.clearTimeout(state.timer);
    const target = state.target;
    state.target = null;
    if (target === null) return;
    if (state.pending === null) void drain(target);
    else state.queued = target;
  }
  function step(direction: number, repeat: boolean, position: number, duration: number | null) {
    state.repeats = repeat && state.direction === direction ? state.repeats + 1 : 0;
    state.direction = direction;
    const stepMs = state.repeats >= 10 ? 60_000 : state.repeats >= 4 ? 30_000 : 10_000;
    const base = state.target ?? state.queued ?? state.pending ?? position;
    state.target = Math.max(0, Math.min(duration ?? Infinity, base + direction * stepMs));
    setPreview(state.target);
    window.clearTimeout(state.timer);
    state.timer = window.setTimeout(commit, 350);
  }
  function release() {
    state.repeats = state.direction = 0;
    if (state.target !== null) {
      window.clearTimeout(state.timer);
      state.timer = window.setTimeout(commit, 250);
    }
  }
  function cancel() {
    if (state.target === null) return false;
    window.clearTimeout(state.timer);
    state.target = null;
    state.direction = state.repeats = 0;
    setPreview(state.queued ?? state.pending);
    return true;
  }
  return { preview, step, release, commit, cancel, active: () => state.target !== null };
}
