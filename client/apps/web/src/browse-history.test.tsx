import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { Link, MemoryRouter, Route, Routes, useNavigate } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import { BrowseHistory, useBrowseState } from "./browse-history";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it("returns to the same item in a remounted filtered rail with both scroll offsets", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  function Browse() {
    const [filter, setFilter] = useBrowseState("filter", "");
    const [ready, setReady] = useState(false);
    useEffect(() => {
      const timer = setTimeout(() => setReady(true), 10);
      return () => clearTimeout(timer);
    }, []);
    return <div data-testid="outer"><button onClick={() => setFilter("drama")}>Filter</button>
      <div data-browse-rail="First"><Link to="/title">Other copy</Link></div>
      {filter && ready && <div data-testid="rail" data-browse-rail="Drama"><Link to="/title">Arrival</Link></div>}
    </div>;
  }
  function Detail() {
    const navigate = useNavigate();
    return <button onClick={() => navigate(-1)}>Back</button>;
  }
  render(<MemoryRouter><main id="browse-content"><BrowseHistory><Routes>
    <Route path="/" element={<Browse/>}/><Route path="/title" element={<Detail/>}/>
  </Routes></BrowseHistory></main></MemoryRouter>);
  fireEvent.click(screen.getByRole("button", {name: "Filter"}));
  const card = await screen.findByRole("link", {name: "Arrival"});
  screen.getByTestId("outer").scrollTop = 560;
  screen.getByTestId("rail").scrollLeft = 340;
  card.focus();
  fireEvent.click(card);
  fireEvent.click(await screen.findByRole("button", {name: "Back"}));
  await waitFor(() => expect(screen.getByRole("link", {name: "Arrival"})).toHaveFocus());
  expect(screen.getByTestId("outer").scrollTop).toBe(560);
  expect(screen.getByTestId("rail").scrollLeft).toBe(340);
});

it("keeps focus in the same TV shelf when the focused card is removed asynchronously", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  function Shelf({ titles }: { titles: string[] }) {
    return <MemoryRouter><main id="browse-content"><BrowseHistory>
      <div data-browse-rail="Up next">{titles.map(title => <button data-browse-item={title} key={title}>{title}</button>)}</div>
      <div data-browse-rail="Other"><button>Other shelf</button></div>
    </BrowseHistory></main></MemoryRouter>;
  }
  const view = render(<Shelf titles={["First", "Completed", "Next"]} />);
  screen.getByRole("button", { name: "Completed" }).focus();
  view.rerender(<Shelf titles={["First", "Next"]} />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Next" })).toHaveFocus());
});
