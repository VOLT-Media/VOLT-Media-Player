import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { TitleFacts, TitleIdentity, type RichTitle } from "./title-preview";
import type { PlayerTitleCard } from "@volt/web-foundation";

afterEach(cleanup);
const card = { title: "A title", subtitle: "2026", runtimeMs: 7_560_000 } as PlayerTitleCard;
describe("hydrated title presentation", () => {
  it("shows the correct text heading when server validation rejects a wordmark", () => {
    const { container } = render(<h1><TitleIdentity title="We're the Millers" logoUrl={null} /></h1>);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByRole("heading", { name: "We're the Millers" }).textContent).toBe("We're the Millers");
  });
  it("uses a supplied logo and falls back to the accessible title when it fails", () => {
    const { container } = render(<h1><TitleIdentity title="A title" logoUrl="/artwork/cache/logo/image.webp" /></h1>);
    expect(screen.getByRole("heading", { name: "A title" })).toBeTruthy();
    expect(container.querySelector("img")?.getAttribute("src")).toContain("/image.webp");
    fireEvent.error(container.querySelector("img")!);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText("A title")).toBeTruthy();
  });
  it("renders the complete metadata line in the requested order", () => {
    const detail = { runtimeMs: card.runtimeMs, mediaFeatures: ["4K", "HDR", "Dolby Vision", "Dolby Atmos"], metadata: {
      year: 2026, officialRating: "12", combinedRating: 8.35,
      ratings: [{ source: "imdb", normalized: 8.4 }, { source: "tmdb", normalized: 8.3 }],
    }} as RichTitle;
    const { container } = render(<TitleFacts detail={detail} fallback={card} />);
    expect(container.textContent).toMatch(/2026.*8\.3.*12.*2h 6m.*4K.*HDR.*Dolby Atmos.*Dolby Vision/);
    expect(screen.getByLabelText(/from 2 providers/).getAttribute("title")).toContain("imdb: 8.4/10");
  });
  it("does not invent an age certificate, score or media format before hydration", () => {
    const { container } = render(<TitleFacts detail={null} fallback={card} />);
    expect(container.textContent).toBe("20262h 6m");
    expect(container.querySelector(".format-badge")).toBeNull();
  });
  it("shows a downloaded video's channel before and after loading its title details", () => {
    const fallback = { subtitle: "Creator channel", kind: "MOVIE", runtimeMs: null } as const;
    const { rerender } = render(<TitleFacts detail={null} fallback={fallback} />);
    expect(screen.getByText("Creator channel")).toBeVisible();

    const detail = { kind: "MOVIE", subtitle: "Creator channel", metadata: { year: 2025 } } as RichTitle;
    rerender(<TitleFacts detail={detail} fallback={{ ...fallback, subtitle: null }} />);
    expect(screen.getByText("Creator channel")).toBeVisible();
    expect(screen.getByText("2025")).toBeVisible();
  });
});
