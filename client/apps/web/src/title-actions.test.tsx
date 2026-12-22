import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "./runtime/module";
import { CastShelf, PersonPage, PERSON_ROUTE, type Person, type TitleCredit } from "./people";
import { RatingButton, WatchedButton } from "./title-actions";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const runtimeWith = (methods: Partial<Record<keyof VoltRuntimeLike, unknown>>) => methods as unknown as VoltRuntimeLike;

it("marks one episode, and shows the new state before the server answers", async () => {
  let answer!: () => void;
  const setUserItemPlayed = vi.fn(() => new Promise<void>(resolve => { answer = resolve; }));
  render(<WatchedButton compact runtime={runtimeWith({ setUserItemPlayed })} itemRefs={["episode:1"]} played={false} subject="Pilot" />);
  fireEvent.click(screen.getByRole("button", { name: "Mark as watched: Pilot" }));
  expect(screen.getByRole("button", { name: "Mark as unwatched: Pilot" })).toHaveAttribute("aria-pressed", "true");
  expect(setUserItemPlayed).toHaveBeenCalledWith("episode:1", true, null);
  // A second press while saving is ignored rather than sent out of order.
  fireEvent.click(screen.getByRole("button"));
  expect(setUserItemPlayed).toHaveBeenCalledTimes(1);
  answer();
  await waitFor(() => expect(screen.getByRole("button")).toHaveAttribute("aria-busy", "false"));
});

it("marks a season in one request and puts the button back when saving fails", async () => {
  const setUserItemsPlayed = vi.fn().mockRejectedValue(new Error("offline"));
  render(<WatchedButton whole="season" runtime={runtimeWith({ setUserItemsPlayed })} itemRefs={["episode:1", "episode:2"]} played={false} subject="Season 1" />);
  fireEvent.click(screen.getByRole("button", { name: "Mark season watched" }));
  expect(setUserItemsPlayed).toHaveBeenCalledWith(["episode:1", "episode:2"], true);
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t save Season 1");
  expect(screen.getByRole("button", { name: "Mark season watched" })).toHaveAttribute("aria-pressed", "false");
});

it("rates with five stars, clears the rating, and closes on Back without leaving the page", async () => {
  const setUserItemRating = vi.fn().mockResolvedValue({});
  const onKeyDown = vi.fn();
  render(<div onKeyDown={onKeyDown}><RatingButton runtime={runtimeWith({ setUserItemRating })} itemRef="movie:1" rating={6} title="Arrival" /></div>);
  const button = screen.getByRole("button", { name: "Your rating: 3 of 5 stars. Change" });
  fireEvent.click(button);
  expect(screen.getByRole("button", { name: "3 stars, OK" })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(screen.queryByRole("group")).toBeNull();
  expect(button).toHaveFocus();
  expect(onKeyDown).not.toHaveBeenCalled();
  fireEvent.click(button);
  fireEvent.click(screen.getByRole("button", { name: "5 stars, Great" }));
  expect(setUserItemRating).toHaveBeenLastCalledWith("movie:1", 10);
  fireEvent.click(await screen.findByRole("button", { name: "Your rating: 5 of 5 stars. Change" }));
  await waitFor(() => fireEvent.click(screen.getByRole("button", { name: "Clear" })));
  await waitFor(() => expect(setUserItemRating).toHaveBeenLastCalledWith("movie:1", null));
  expect(screen.getByRole("button", { name: "Rate Arrival" })).toHaveFocus();
});

const credit = (id: string, name: string, character: string, position: number): TitleCredit =>
  ({ person: { id, name, photoUrl: null }, kind: "CAST", character, job: null, position });

it("lists each actor once with every part, and nothing for a title without a cast", () => {
  const { rerender } = render(<MemoryRouter><CastShelf credits={[credit("a", "Ada", "Twin", 0), credit("b", "Ben", "Guard", 1), credit("a", "Ada", "Other twin", 2)]} /></MemoryRouter>);
  expect(screen.getAllByRole("link").map(link => link.getAttribute("href"))).toEqual(["/player/person/a", "/player/person/b"]);
  expect(screen.getByText("Twin / Other twin")).toBeInTheDocument();
  rerender(<MemoryRouter><CastShelf credits={[]} /></MemoryRouter>);
  expect(screen.queryByText("Cast")).toBeNull();
});

it("shows a person's titles, and recovers when the first load fails", async () => {
  const person: Person = { id: "a", name: "Ada", biography: null, photoUrl: null, birthday: "1980-04-02", deathday: null, birthplace: "Leeds",
    titles: [{ itemKind: "SERIES", itemId: "1", title: "Dawn", year: 2010, posterUrl: null, character: "Twin", job: null, librarySlug: "tv", titleSlug: "dawn" }] };
  const loadPerson = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue({ person });
  render(<MemoryRouter initialEntries={["/player/person/a"]}><Routes>
    <Route path={PERSON_ROUTE} element={<PersonPage runtime={runtimeWith({ loadPerson })} revision={0} />} />
  </Routes></MemoryRouter>);
  fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("heading", { name: "Ada" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: /Dawn/ })).toHaveAttribute("href", "/player/tv/dawn");
  await waitFor(() => expect(document.title).toBe("Ada · VOLT"));
});
