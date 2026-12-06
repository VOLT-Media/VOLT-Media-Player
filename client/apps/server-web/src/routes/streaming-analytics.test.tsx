import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
vi.mock("../session", () => ({ useHandleGraphqlError: () => {} }));
import { UploadGraph, mergeUploadHistory } from "./streaming-analytics";
import { chartSegments } from "./chart-series";

describe("Upload graph", () => {
  it("uses measured local and remote rates and leaves unavailable samples empty", () => {
    const view = render(<UploadGraph points={[]} />);
    expect(screen.getByText(/Collecting upload samples/)).toBeVisible();
    expect(screen.queryByRole("img")).toBeNull();
    view.rerender(<UploadGraph points={[{ occurredAtMs: 60000, localBytesPerSec: 125000, remoteBytesPerSec: 250000 }]} systemPoints={[{ occurredAtMs: 60000, txBytesPerSec: 500000 }]} />);
    expect(screen.getByText("1.00 Mbps")).toBeVisible();
    expect(screen.getByText("2.00 Mbps")).toBeVisible();
    expect(screen.getByText("3.00 Mbps")).toBeVisible();
    expect(screen.getByText("4.00 Mbps")).toBeVisible();
    expect(screen.getByRole("img").querySelectorAll("polyline")).toHaveLength(2);
    expect(screen.getByRole("img").querySelector(".chart-line--system")).not.toBeNull();
    expect(screen.getByRole("img").querySelector(".chart-line--volt")).not.toBeNull();
  });
  it("aligns timestamps and preserves unavailable samples instead of claiming zero", () => {
    const points = mergeUploadHistory([{ occurredAtMs: 120000, localBytesPerSec: 0, remoteBytesPerSec: 0 }], [{ occurredAtMs: 60000, txBytesPerSec: 40 }]);
    expect(points.map(p => [p.occurredAtMs, p.system, p.volt])).toEqual([[60000, 40, null], [120000, null, 0]]);
    expect(chartSegments([1, null, 0, 2, NaN, 4], n => n, n => n ?? 0, n => n)).toEqual(["1,1", "0,0 2,2", "4,4"]);
  });
});
