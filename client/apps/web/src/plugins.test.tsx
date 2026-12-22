import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginResult, PluginView } from "@volt/web-ui";
import type { VoltRuntimeLike } from "./runtime/module";

const ask = vi.fn();
vi.mock("./auth/account-request", () => ({ accountRequest: ask }));
const { PLUGIN_PAGE_ROUTE, PlayerPluginPage, PluginSearchOffers } = await import("./plugins");

const runtime = { authSnapshot: () => ({ access_token: "token" }) } as unknown as VoltRuntimeLike;
const computer = navigator.userAgent;
let view: PluginView;
let answers: Array<PluginResult | Error>;
let sent: Array<Record<string, unknown>>;

const item = { title: "Dune", text: [], poster: true, actions: [] };
const page = (change: Partial<PluginView>): PluginView => ({ title: "Requests", sections: [], ...change });
const button = { label: "Ask for it", description: "Ask for Dune", style: "secondary" as const, action: "ask", values: { id: 7 } };

function Address() { return <code>{useLocation().pathname + useLocation().search}</code>; }
function open(path = "/player/plugins/requests/ask") {
  render(<MemoryRouter initialEntries={[path]}><Routes><Route path={PLUGIN_PAGE_ROUTE} element={<PlayerPluginPage runtime={runtime} />} /><Route path="*" element={null} /></Routes><Address /></MemoryRouter>);
}
const use = (agent: string) => Object.defineProperty(navigator, "userAgent", { value: agent, configurable: true });

beforeEach(() => {
  view = page({}); answers = []; sent = [];
  ask.mockReset().mockImplementation(async (query: string, variables: Record<string, unknown>) => {
    sent.push(variables);
    if (query.includes("pluginPages")) return { pluginPages: [{ plugin: "requests", page: "ask", where: "player", title: "Requests", searchText: "Not here?", searchButton: "Ask for it" }, { plugin: "quiet", page: "a", where: "player", title: "Quiet", searchText: null, searchButton: null }] };
    if (!query.startsWith("mutation")) return { pluginPage: view };
    const answer = answers.shift()!;
    if (answer instanceof Error) throw answer;
    return { runPluginAction: answer };
  });
});
afterEach(() => { cleanup(); use(computer); });

describe("a plugin's page", () => {
  it("draws what the plugin describes, with moments in this device's own time", async () => {
    view = page({ intro: "Ask for something.", sections: [
      { title: "Yours", items: [{ ...item, subtitle: "Movie, 2021", badge: { text: "Ready", tone: "good" }, text: ["Asked <time:1766000000000>", "<img src=x>"],
        actions: [{ label: "Watch", style: "primary", open_title: "movie:abc" }] }] },
      { title: "Declined", items: [], empty: "Nothing here." },
    ] });
    open();
    const row = within(await screen.findByRole("listitem", { name: "Dune" }));
    expect(row.getByRole("link", { name: "Watch" })).toHaveAttribute("href", "/player/open/movie:abc");
    expect(row.getByText(/^Asked .*2025/)).toBeInTheDocument();
    expect(row.getByText("<img src=x>")).toBeInTheDocument();
    expect(screen.getByText("Nothing here.")).toBeInTheDocument();
  });

  it("runs an action, says what happened and keeps the remote's place", async () => {
    view = page({ sections: [{ items: [{ ...item, actions: [button] }] }] });
    answers = [{ notice: "You asked for Dune.", view: page({ sections: [{ items: [{ ...item, badge: { text: "Waiting", tone: "neutral" } }] }] }) }];
    open();
    const press = await screen.findByRole("button", { name: "Ask for Dune" });
    press.focus();
    await userEvent.click(press);
    expect(await screen.findByRole("status")).toHaveTextContent("You asked for Dune.");
    expect(sent.at(-1)).toMatchObject({ plugin: "requests", page: "ask", action: "ask", values: { id: 7 } });
    expect(screen.queryByRole("button", { name: "Ask for Dune" })).toBeNull();
    await waitFor(() => expect(screen.getByRole("listitem", { name: "Dune" })).toContainElement(document.activeElement as HTMLElement));
  });

  it("leads through a form in steps, and keeps what was typed when it is refused", async () => {
    const field = { name: "address", kind: "address" as const, label: "Address", required: true, choices: [] };
    const first = { title: "Link Radarr", fields: [field, { ...field, name: "home", kind: "tick" as const, label: "At home", required: false }], submit: "Check", danger: false, action: "check", values: { kind: "movie" } };
    view = page({ sections: [{ items: [{ ...item, actions: [{ label: "Link", style: "secondary", form: first }] }] }] });
    answers = [new Error("Nothing answers there."), { form: { title: "Choose a folder", fields: [{ ...field, name: "folder", kind: "choice", label: "Folder", choices: [{ value: "1", label: "/films" }, { value: "2", label: "/more" }] }], submit: "Save", danger: false, action: "save" } }, { notice: "Linked.", view: page({}) }];
    open();
    await userEvent.click(await screen.findByRole("button", { name: "Link" }));
    const dialog = () => within(screen.getByRole("dialog"));
    expect(dialog().getByLabelText("Address")).toHaveFocus();
    await userEvent.type(dialog().getByLabelText("Address"), "http://box:7878");
    await userEvent.click(dialog().getByLabelText("At home"));
    await userEvent.click(dialog().getByRole("button", { name: "Check" }));
    expect(await dialog().findByRole("alert")).toHaveTextContent("Nothing answers there.");
    expect(dialog().getByLabelText("Address")).toHaveValue("http://box:7878");
    await userEvent.click(dialog().getByRole("button", { name: "Check" }));
    expect(sent.at(-1)).toMatchObject({ action: "check", values: { kind: "movie", address: "http://box:7878", home: true } });
    await userEvent.selectOptions(await dialog().findByLabelText("Folder"), "/more");
    await userEvent.click(dialog().getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Linked.")).toBeInTheDocument();
    expect(sent.at(-1)).toMatchObject({ action: "save", values: { folder: "2" } });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("puts what is searched for in the address and hands it to the plugin", async () => {
    view = page({ search: { label: "Find a title", placeholder: "Anything" } });
    open();
    fireEvent.change(await screen.findByRole("searchbox", { name: "Find a title" }), { target: { value: "dune" } });
    expect(screen.getByText("/player/plugins/requests/ask?q=dune")).toBeInTheDocument();
    await waitFor(() => expect(sent.at(-1)).toMatchObject({ query: { q: "dune" } }), { timeout: 2000 });
  });

  it("leaves typing on a TV to the Search page", async () => {
    use("Mozilla/5.0 (SMART-TV; Linux; Tizen 7.0)");
    view = page({ search: { label: "Find a title", placeholder: "Anything" }, sections: [{ items: [{ ...item, actions: [button] }] }] });
    open();
    expect(await screen.findByRole("link", { name: "Find a title" })).toHaveAttribute("href", "/player/discover");
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(document.querySelectorAll("[data-browse-primary]")).toHaveLength(1);
  });

  it("says why it cannot be opened and tries again", async () => {
    ask.mockRejectedValueOnce(new Error("This plugin is turned off."));
    open();
    expect(await screen.findByRole("alert")).toHaveTextContent("This plugin is turned off.");
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Requests" })).toBeInTheDocument();
  });
});

describe("a search in the library", () => {
  it("offers to carry on in a plugin that wants it", async () => {
    render(<MemoryRouter><PluginSearchOffers runtime={runtime} query="dune & co" /></MemoryRouter>);
    expect(await screen.findByRole("link", { name: "Ask for it" })).toHaveAttribute("href", "/player/plugins/requests/ask?q=dune%20%26%20co");
    expect(screen.getAllByRole("link")).toHaveLength(1);
  });
});
