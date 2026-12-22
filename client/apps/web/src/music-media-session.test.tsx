// @vitest-environment jsdom
import { render } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useMusicMediaSession } from "./music-media-session";
import type { Track } from "./music-page";

const track: Track = { id: "t", title: "Song", artist: "Band", durationMs: 1000, streamUrl: "/a", format: "mp3", bitrateKbps: null, lyrics: null };
const handlers = new Map<string, MediaSessionActionHandler | null>();
const session = {
  metadata: null as MediaMetadata | null, playbackState: "none",
  setActionHandler: (action: string, handler: MediaSessionActionHandler | null) => { handlers.set(action, handler); },
  setPositionState: vi.fn(),
};

beforeEach(() => {
  Object.defineProperty(navigator, "mediaSession", { configurable: true, value: session });
  vi.stubGlobal("MediaMetadata", class { constructor(init: object) { Object.assign(this, init); } });
});
afterEach(() => {
  delete (navigator as unknown as Record<string, unknown>).mediaSession;
  vi.unstubAllGlobals();
});

function Music({ onNext, playing = true }: { onNext?: () => void; playing?: boolean }) {
  const audio = useRef<HTMLAudioElement>(null);
  useMusicMediaSession(audio, playing ? track : undefined, undefined, "0:t", { onNext, onStop: () => {} });
  return playing ? <audio ref={audio} /> : null;
}

it("shows the track, offers only the queue's directions and clears up", () => {
  const next = vi.fn();
  const view = render(<Music onNext={next} />);
  expect(session.metadata).toMatchObject({ title: "Song", artist: "Band" });
  expect(session.playbackState).toBe("paused");
  handlers.get("nexttrack")!({ action: "nexttrack" });
  expect(next).toHaveBeenCalledOnce();
  expect(handlers.get("previoustrack")).toBeNull();
  view.rerender(<Music playing={false} />);
  expect(session.metadata).toBeNull();
  expect(session.playbackState).toBe("none");
});
