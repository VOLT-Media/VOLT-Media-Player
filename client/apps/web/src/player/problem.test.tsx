import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PlaybackProblem } from "./problem";

afterEach(cleanup);

it("shows what the administrator wrote and offers no technical details", () => {
  const onRetry = vi.fn(), onBack = vi.fn();
  render(<PlaybackProblem message="Error: Stopped by the server administrator: Bedtime" savedAt="12:04"
    onRetry={onRetry} onBack={onBack} onLowerQuality={vi.fn()} />);
  expect(screen.getByRole("heading").textContent).toBe("Playback was stopped");
  expect(screen.getByText("Bedtime")).toBeTruthy();
  expect(screen.getByText("Your place is saved at 12:04.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /lower quality|Technical/ })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Back" }));
  fireEvent.click(screen.getByRole("button", { name: "Play again" }));
  expect(onRetry).toHaveBeenCalledOnce();
  expect(onBack).not.toHaveBeenCalled();
});
