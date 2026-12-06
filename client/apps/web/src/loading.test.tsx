import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { BrowseSkeleton } from "./loading";

describe("browse skeleton", () => {
  it("announces one loading state without image requests or interactive controls", () => {
    const { container } = render(<BrowseSkeleton label="Loading your library" hero />);
    expect(screen.getByRole("status", { name: "Loading your library" })).toHaveAttribute("aria-busy", "true");
    expect(container.querySelectorAll(".skeleton-art")).toHaveLength(12);
    expect(container.querySelectorAll("img, button, a, input, progress")).toHaveLength(0);
    expect(container.querySelector("[aria-hidden=true]")).toContainElement(container.querySelector(".skeleton-art"));
  });
});
