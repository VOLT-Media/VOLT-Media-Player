import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { AppearanceControls, initializeAppearance } from "@volt/web-ui";

afterEach(() => localStorage.clear());

it("restores a tint, saves transparency, and follows changes from another Volt tab", () => {
  localStorage.setItem("volt.appearance.v1", JSON.stringify({ tint: "amber", solid: false }));
  initializeAppearance();
  render(<AppearanceControls />);
  expect(screen.getByRole("button", { name: "Amber" })).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(screen.getByRole("button", { name: "Amethyst" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Reduce transparency" }));
  expect(document.documentElement.dataset.material).toBe("solid");
  expect(JSON.parse(localStorage.getItem("volt.appearance.v1")!)).toEqual({ tint: "amethyst", solid: true });

  act(() => window.dispatchEvent(new StorageEvent("storage", {
    key: "volt.appearance.v1", newValue: "{",
  })));
  expect(document.documentElement.dataset.tint).toBe("lagoon");
  expect(screen.getByRole("checkbox")).not.toBeChecked();
});
