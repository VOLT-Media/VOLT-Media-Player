import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

const graph = vi.hoisted(() => ({ probe: "READY", stream: "READY", packageKind: "windows", check: vi.fn() }));

vi.mock("urql", async original => ({
  ...await original<typeof import("urql")>(),
  useQuery: ({ query }: { query: string }) => query.includes("mediaRuntimeStatus")
    ? [{ data: { mediaRuntimeStatus: { probe: { state: graph.probe }, streamWorker: { state: graph.stream } } }, fetching: false }, graph.check]
    : [{ data: { serverUpdateStatus: { packageKind: graph.packageKind } }, fetching: false }, vi.fn()],
}));

import { MediaToolsNotice } from "./media-tools";

afterEach(() => { cleanup(); Object.assign(graph, { probe: "READY", stream: "READY", packageKind: "windows" }); });

it("says nothing while FFmpeg works", () => {
  expect(render(<MediaToolsNotice />).container).toBeEmptyDOMElement();
});

it("explains an empty library and how to fix it on this kind of server", async () => {
  Object.assign(graph, { probe: "DEGRADED", stream: "DEGRADED" });
  const view = render(<MediaToolsNotice />);
  expect(screen.getByRole("alert")).toHaveTextContent("won’t appear in your libraries");
  expect(screen.getByRole("alert")).toHaveTextContent("resources\\media-tools");
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(graph.check).toHaveBeenCalledWith({ requestPolicy: "network-only" });
  graph.packageKind = "macos";
  view.rerender(<MediaToolsNotice />);
  expect(screen.getByRole("alert")).toHaveTextContent("brew install ffmpeg");
});

it("does not blame the library when only conversion is affected", () => {
  graph.stream = "UNAVAILABLE";
  render(<MediaToolsNotice />);
  expect(screen.getByRole("alert")).toHaveTextContent("won’t start");
  expect(screen.getByRole("alert")).not.toHaveTextContent("libraries");
});
