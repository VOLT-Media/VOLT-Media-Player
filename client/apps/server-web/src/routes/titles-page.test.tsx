import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AuthSnapshot } from "@volt/web-foundation";

const useQueryMock = vi.fn();
const queryMock = vi.fn();
const mutationMock = vi.fn();
const client = {
  query: (query: string, variables: unknown) => ({ toPromise: () => queryMock(query, variables) }),
  mutation: (query: string, variables: unknown) => ({ toPromise: () => mutationMock(query, variables) }),
};

vi.mock("urql", async importOriginal => ({ ...(await importOriginal<typeof import("urql")>()), useQuery: useQueryMock }));
vi.mock("../session", () => ({ useSessionClient: () => client, useHandleGraphqlError: () => {} }));
vi.mock("../invalidation", () => ({ useReexecuteOnInvalidation: () => {} }));

const { ARTWORK_QUERY, MATCHES_QUERY, MATCH_MUTATION, RESET_ARTWORK_MUTATION, SET_ARTWORK_MUTATION, SOURCES_QUERY, TITLES_QUERY, TITLE_QUERY, TMDB_KEY_MUTATION, TitlesPage, UPDATE_DETAILS_MUTATION } = await import("./titles-page");

const crash = {
  kind: "MOVIE", id: "m1", title: "Crash", sortTitle: null, summary: "A film.", year: 2005, genres: ["Drama"],
  posterUrl: "/artwork/cache/a/poster.webp", backgroundUrl: null, provider: "tmdb", references: [{ namespace: "tmdb", value: "1640" }],
  matchIsFixed: false, usesFileDetails: false, editedFields: [] as string[], files: ["Crash.mkv"], fileCount: 1, suggestedSearch: "Crash", suggestedYear: null,
};
const row = { kind: "MOVIE", id: "m1", libraryName: "Films", title: "Crash", year: 2005, posterUrl: null, provider: "tmdb", usesFileDetails: false };
let titles: { total: number; items: Array<Partial<typeof row>> };
let sources: Record<string, unknown>;

function show(path = "/admin/titles", role = "admin") {
  const auth = { access_token: "token", viewer: { profile: { role } }, access: { global: [] } } as unknown as AuthSnapshot;
  return render(<MemoryRouter initialEntries={[path]}><TitlesPage auth={auth} /></MemoryRouter>);
}

beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  titles = { total: 2, items: [row, { ...row, id: "m2", title: "Holiday", provider: null as unknown as string }] };
  sources = { smgConfigured: false, smgReady: false, smgMessage: "Not set up.", tmdbReady: true, tmdbKeySource: "SAVED" };
  useQueryMock.mockImplementation(({ query }: { query: string }) => [{
    fetching: false,
    data: query === TITLES_QUERY ? { adminTitles: titles } : query === SOURCES_QUERY ? { metadataSources: sources }
      : query === ARTWORK_QUERY ? { titleArtworkOptions: [
        { slot: "POSTER", url: "https://image.tmdb.org/t/p/original/x.jpg", previewUrl: "https://image.tmdb.org/t/p/w342/x.jpg", language: "en", width: 2000, height: 3000 },
      ] } : undefined,
  }, vi.fn()]);
  queryMock.mockImplementation(async (query: string) => ({ data: query === TITLE_QUERY ? { adminTitle: crash } : { searchTitleMatches: [
    { reference: { namespace: "tmdb", value: "1640" }, title: "Crash", originalTitle: null, year: 2005, overview: null, posterUrl: null },
    { reference: { namespace: "tmdb", value: "884" }, title: "Crash", originalTitle: null, year: 1996, overview: "Another film.", posterUrl: null },
  ] } }));
  mutationMock.mockResolvedValue({ data: { title: { ...crash, matchIsFixed: true, year: 1996 } } });
});
afterEach(() => { cleanup(); vi.clearAllMocks(); vi.unstubAllGlobals(); });

describe("titles and artwork", () => {
  it("lists titles, marks the unmatched ones and filters on the server", async () => {
    const user = userEvent.setup();
    show();
    const list = screen.getByRole("list", { name: "Titles" });
    expect(within(list).getAllByRole("button")).toHaveLength(2);
    expect(within(list).getAllByText("Needs a match")).toHaveLength(1);
    await user.click(screen.getByRole("checkbox", { name: "Only titles that need a match" }));
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "cra");
    await waitFor(() => expect(useQueryMock).toHaveBeenCalledWith(expect.objectContaining({
      variables: { input: { search: "cra", kind: null, needsMatch: true, limit: 60 } },
    })));
  });

  it("fixes a wrong match from the search results", async () => {
    const user = userEvent.setup();
    show();
    await user.click(screen.getByRole("button", { name: /^Crash/ }));
    await user.click(await screen.findByRole("button", { name: "Search" }));
    expect(queryMock).toHaveBeenLastCalledWith(MATCHES_QUERY, { id: "m1", query: "Crash", year: null });
    expect(await screen.findByRole("button", { name: "Crash 2005 is the current match" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Use Crash 1996" }));
    expect(mutationMock).toHaveBeenCalledWith(MATCH_MUTATION, { id: "m1", reference: { namespace: "tmdb", value: "884" } });
    expect(await screen.findByText("Matched with Crash.")).toBeInTheDocument();
    expect(screen.getByText("You chose this match from TMDB.")).toBeInTheDocument();
  });

  it("opens a title from a link and closes with the button", async () => {
    const user = userEvent.setup();
    show("/admin/titles?item=m1");
    expect(await screen.findByRole("dialog", { name: "Crash (2005)" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("changes the poster, uploads one and restores the original", async () => {
    const user = userEvent.setup();
    queryMock.mockResolvedValue({ data: { adminTitle: { ...crash, editedFields: ["poster"] } } });
    mutationMock.mockResolvedValue({ data: { title: { ...crash, editedFields: ["poster"] } } });
    const upload = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", upload);
    show("/admin/titles?item=m1");
    await user.click(await screen.findByRole("button", { name: "Artwork" }));
    await user.click(screen.getByRole("button", { name: "Use poster 1, 2000 by 3000" }));
    expect(mutationMock).toHaveBeenCalledWith(SET_ARTWORK_MUTATION, { id: "m1", slot: "POSTER", url: "https://image.tmdb.org/t/p/original/x.jpg" });

    const file = new File(["x"], "mine.png", { type: "image/png" });
    await user.upload(screen.getByLabelText("Upload a poster"), file);
    expect(upload).toHaveBeenCalledWith("/artwork/title/m1/poster", expect.objectContaining({ method: "POST", body: file }));
    expect(await screen.findByText("Your picture is in use.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Use the original pictures" }));
    expect(mutationMock).toHaveBeenLastCalledWith(RESET_ARTWORK_MUTATION, { id: "m1" });
  });

  it("explains a refused upload", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false, json: async () => ({ error: "Choose a JPEG, PNG or WebP picture." }) }));
    show("/admin/titles?item=m1");
    await user.click(await screen.findByRole("button", { name: "Artwork" }));
    fireEvent.change(screen.getByLabelText("Upload a poster"), { target: { files: [new File(["x"], "a.svg")] } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Choose a JPEG, PNG or WebP picture.");
  });

  it("saves edited details", async () => {
    const user = userEvent.setup();
    show("/admin/titles?item=m1");
    await user.click(await screen.findByRole("button", { name: "Details" }));
    const name = screen.getByRole("textbox", { name: "Title" });
    await user.clear(name);
    await user.type(name, "Crash!");
    await user.click(screen.getByRole("button", { name: "Save details" }));
    expect(mutationMock).toHaveBeenCalledWith(UPDATE_DETAILS_MUTATION, {
      id: "m1", input: { title: "Crash!", sortTitle: null, year: 2005, summary: "A film.", genres: ["Drama"] },
    });
  });

  it("asks for a TMDB key when no source is connected, and only from administrators", async () => {
    const user = userEvent.setup();
    sources = { ...sources, tmdbReady: false, tmdbKeySource: null };
    mutationMock.mockResolvedValue({ data: { setTmdbApiKey: sources } });
    const page = show();
    await user.type(screen.getByLabelText("TMDB API key"), " abc ");
    await user.click(screen.getByRole("button", { name: "Save key" }));
    expect(mutationMock).toHaveBeenCalledWith(TMDB_KEY_MUTATION, { key: "abc" });
    expect(await screen.findByText(/TMDB is connected/)).toBeInTheDocument();
    page.unmount();
    show("/admin/titles", "user");
    expect(screen.queryByLabelText("TMDB API key")).not.toBeInTheDocument();
  });
});
