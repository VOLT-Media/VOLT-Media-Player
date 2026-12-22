import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "./runtime/module";
import { formatFileSize, TitleVersions, useTitleVersions, type PlayableVersion } from "./title-versions";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const info = (videoCodec: string) => ({ width: 1920, height: 1080, videoCodec, videoBitDepth: 8, frameRate: 24, bitrateBps: 5_000_000, audio: [], subtitles: [] });

const version = (id: string, feature: string, changes: Partial<PlayableVersion> = {}): PlayableVersion => ({
  mediaSourceId: id, fileName: `Film ${feature}.mkv`, edition: null, fileSizeBytes: 2_140_000_000,
  durationMs: 6_000_000, mediaInfo: info("h264"), mediaFeatures: [feature], method: "DIRECT_FILE",
  isChosen: false, isSelected: false, ...changes,
});

/** Keeps the choice like the server does: the choice plays, else the first version. */
function server(initial: PlayableVersion[]) {
  let choice: string | null = null;
  return {
    authSnapshot: () => ({ viewer: null }),
    loadPlayableVersions: vi.fn(async () => ({ playableVersions: initial.map((item, index) => ({
      ...item, isChosen: item.mediaSourceId === choice, isSelected: choice ? item.mediaSourceId === choice : index === 0,
    })) })),
    setPlayableVersion: vi.fn(async (_ref: string, id?: string | null) => { choice = id ?? null; return { setPlayableVersion: true }; }),
  };
}

function Page({ runtime }: { runtime: unknown }) {
  const versions = useTitleVersions(runtime as VoltRuntimeLike, "movie:1", 0);
  return <TitleVersions {...versions} title="Film" />;
}

it("lists each version with its size, and remembers a choice until Automatic is picked", async () => {
  const runtime = server([version("a", "1080p"), version("b", "720p", { fileSizeBytes: 700_000_000, mediaInfo: info("hevc") })]);
  render(<Page runtime={runtime} />);
  expect(await screen.findByRole("button", { name: /Automatic.*Best for this device: 1080p/ })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("button", { name: /^1080p/ })).toHaveTextContent("2.1 GB · H.264");
  const small = screen.getByRole("button", { name: /^720p/ });
  expect(small).toHaveTextContent("700 MB · HEVC");
  fireEvent.click(small);
  await waitFor(() => expect(small).toHaveAttribute("aria-pressed", "true"));
  expect(runtime.setPlayableVersion).toHaveBeenLastCalledWith("movie:1", "b");
  fireEvent.click(screen.getByRole("button", { name: /Automatic/ }));
  await waitFor(() => expect(small).toHaveAttribute("aria-pressed", "false"));
  expect(runtime.setPlayableVersion).toHaveBeenLastCalledWith("movie:1", null);
});

it("tells apart cuts, files that look alike, and versions this device can't play", async () => {
  render(<Page runtime={server([
    version("a", "4K", { edition: "Director's Cut", durationMs: 7_200_000, method: "UNSUPPORTED" }),
    version("b", "1080p", { fileName: "one.mkv" }), version("c", "1080p", { fileName: "two.mkv", method: "HLS_TRANSCODE" }),
  ])} />);
  const cut = await screen.findByRole("button", { name: /^Director's Cut · 4K/ });
  expect(cut).toBeDisabled();
  expect(cut).toHaveTextContent("Can’t play on this device");
  expect(cut).not.toHaveTextContent(".mkv");
  expect(screen.getByRole("button", { name: /one\.mkv/ })).toHaveTextContent(/1h 40m|1 h 40|100 min/);
  expect(screen.getByRole("button", { name: /two\.mkv/ })).toHaveTextContent("Converted for this device");
});

it("shows nothing for a single file or a server without versions, and says when saving fails", async () => {
  const single = server([version("a", "1080p")]);
  const { container, unmount } = render(<Page runtime={single} />);
  await waitFor(() => expect(single.loadPlayableVersions).toHaveBeenCalled());
  expect(container).toBeEmptyDOMElement();
  unmount();
  const old = render(<Page runtime={{ authSnapshot: () => ({ viewer: null }) }} />);
  expect(old.container).toBeEmptyDOMElement();
  old.unmount();
  const failing = server([version("a", "1080p"), version("b", "720p")]);
  failing.setPlayableVersion.mockRejectedValue(new Error("offline"));
  render(<Page runtime={failing} />);
  fireEvent.click(await screen.findByRole("button", { name: /^720p/ }));
  expect(await screen.findByRole("alert")).toHaveTextContent("couldn’t be saved");
});

it("writes file sizes the way people read them", () => {
  expect([12_000, 700_000_000, 1_000_000_000, 54_400_000_000].map(formatFileSize)).toEqual(["1 MB", "700 MB", "1.0 GB", "54 GB"]);
});
