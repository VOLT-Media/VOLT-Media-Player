import { cleanup, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { InfiniteLoader } from "./library-extras";

afterEach(cleanup);

it("loads more when focus reached the last rows while a batch was still loading", () => {
  const scope = createRef<HTMLElement>();
  const onLoadMore = vi.fn();
  const view = (loading: boolean) => <section ref={scope}>
    <div className="library-catalog-grid">{Array.from({ length: 40 }, (_, n) => <button key={n} className="browse-title">Film {n}</button>)}</div>
    <InfiniteLoader hasMore loading={loading} failed={false} onLoadMore={onLoadMore} scope={scope} />
  </section>;
  const { rerender } = render(view(true));
  screen.getByText("Film 39").focus();
  expect(onLoadMore).not.toHaveBeenCalled();
  rerender(view(false));
  expect(onLoadMore).toHaveBeenCalledTimes(1);
  cleanup();

  // Focus further up is no reason to load.
  onLoadMore.mockClear();
  const next = render(view(true));
  screen.getByText("Film 3").focus();
  next.rerender(view(false));
  expect(onLoadMore).not.toHaveBeenCalled();
});
