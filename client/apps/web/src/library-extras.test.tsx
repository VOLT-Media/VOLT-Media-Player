import { render, screen } from "@testing-library/react";
import { useRef } from "react";
import { expect, it, vi } from "vitest";

import { InfiniteLoader } from "./library-extras";

function Library({ loading, onLoadMore }: { loading: boolean; onLoadMore: () => void }) {
  const scope = useRef<HTMLElement>(null);
  return (
    <section ref={scope}>
      <div className="library-catalog-grid"><a className="browse-title" href="/last">Last title</a></div>
      <InfiniteLoader hasMore loading={loading} failed={false} onLoadMore={onLoadMore} scope={scope} />
    </section>
  );
}

it("loads more when focus reached the last titles before the loader was ready", () => {
  const onLoadMore = vi.fn();
  const { rerender } = render(<Library loading onLoadMore={onLoadMore} />);
  screen.getByRole("link").focus();
  expect(onLoadMore).not.toHaveBeenCalled();
  rerender(<Library loading={false} onLoadMore={onLoadMore} />);
  expect(onLoadMore).toHaveBeenCalledTimes(1);
});
