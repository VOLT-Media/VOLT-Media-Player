import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ScanStatusPanel } from "./scan-status-popup";

const root = { name: "My movies", scanJobId: "library.scan_root.movies" };
const run = {
  id: "run-1",
  jobId: root.scanJobId,
  state: "RUNNING" as const,
  progressPercent: 42,
  progressMessage: "Checking folders",
};
const snapshot = {
  libraryRoots: [root],
  queued: { nodes: [] },
  running: { nodes: [run] },
  cancelling: { nodes: [] },
};

describe("admin library scan popup", () => {
  it("displays the library name, status and progress, then hides when the scan ends", () => {
    const { rerender } = render(<ScanStatusPanel snapshot={snapshot} />);
    expect(screen.getByRole("complementary", { name: "Library scans" })).toBeInTheDocument();
    expect(screen.getByText("My movies")).toBeInTheDocument();
    expect(screen.getByText("Scanning · 42%")).toBeInTheDocument();
    expect(screen.getByText("Checking folders")).toBeInTheDocument();
    expect(screen.getByRole("progressbar", { name: "Scan progress for My movies" })).toHaveAttribute("value", "42");

    rerender(<ScanStatusPanel snapshot={{ ...snapshot, running: { nodes: [] } }} />);
    expect(screen.queryByLabelText("Library scans")).not.toBeInTheDocument();
  });

  it("shows queued scans without inventing a percentage and ignores non-scan jobs", () => {
    render(<ScanStatusPanel snapshot={{
      ...snapshot,
      queued: { nodes: [{ ...run, state: "QUEUED", progressPercent: null, progressMessage: null }] },
      running: { nodes: [{ ...run, id: "other", jobId: "artifacts.probe" }] },
    }} />);
    expect(screen.getByText("Queued")).toBeInTheDocument();
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    expect(screen.queryByText("Checking folders")).not.toBeInTheDocument();
  });
});
