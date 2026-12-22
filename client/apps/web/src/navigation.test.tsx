import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { BrowseContentFocus, BrowseNavigationSupport, directionalTarget, revealFocused } from "./navigation";
function place(element: HTMLElement, left: number, top: number, width = 100, height = 60) {
  vi.spyOn(element, "getBoundingClientRect").mockReturnValue({left,top,width,height,right:left+width,bottom:top+height,x:left,y:top,toJSON:()=>({})});
}
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
describe("browse navigation", () => {
  it("keeps a remote on the same shelf before moving between rows", () => {
    const items = Array.from({length:4}, () => document.createElement("button"));
    place(items[0], 0, 0); place(items[1], 120, 0); place(items[2], 120, 120); place(items[3], 0, 120);
    expect(directionalTarget(items[0], items, "ArrowRight")).toBe(items[1]);
    expect(directionalTarget(items[0], items, "ArrowDown")).toBe(items[3]);
    expect(directionalTarget(items[0], items, "ArrowLeft")).toBeUndefined();
  });
  it("moves vertically between Home media rows and keeps both the hero and section links reachable", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport/><div className="home-layout">
      <div className="home-feature"><button className="primary-button">Resume</button><button>More info</button></div>
      <section className="home-continue" data-browse-rail="Up next">
        <div data-browse-card><button data-browse-primary>A</button><button data-browse-details>Details A</button></div>
        <div data-browse-card><button data-browse-primary>B</button></div>
      </section>
      <section className="recent-grid"><div className="shelf-heading"><a href="#movies">View library</a></div>
        <div className="expandable-grid">{["Film A","Film B","Film C"].map(name =>
          <article key={name} data-browse-card><button data-browse-primary>{name}</button></article>)}</div>
      </section>
    </div></MemoryRouter>);
    const [play, info, a, details, b, first, second, last] = screen.getAllByRole("button");
    const library = screen.getByRole("link");
    place(play, 0, 0); place(info, 150, 0);
    place(a.closest("section")!, 0, 140, 340, 60);
    place(a, 0, 140); place(details, 30, 145); place(b, 150, 140);
    place(library, 290, 225, 50, 18);
    place(first, 0, 270); place(second, 150, 270); place(last, 0, 360);
    play.focus();
    function move(key: string, expected: HTMLElement) {
      fireEvent.keyDown(document.activeElement!, { key }); expect(expected).toHaveFocus();
    }
    move("ArrowDown", a); move("ArrowRight", b); move("ArrowUp", play);
    move("ArrowDown", a); move("ArrowDown", first); move("ArrowRight", second);
    move("ArrowRight", last); move("ArrowRight", library); move("ArrowLeft", last);
    move("ArrowUp", first); move("ArrowUp", a);
  });
  it.each([["VIDAA/7.0",true],["Windows NT 10.0",false]])("only TVs use spatial arrow navigation (%s)", (agent, television) => {
    vi.spyOn(navigator,"userAgent","get").mockReturnValue(String(agent));
    render(<MemoryRouter initialEntries={["/player"]}><BrowseNavigationSupport/><button>First</button><button>Second</button><input aria-label="Search"/></MemoryRouter>);
    const first=screen.getByText("First"), second=screen.getByText("Second");
    place(first,0,0);place(second,120,0); first.focus();
    fireEvent.keyDown(first,{key:"ArrowRight"});
    expect(document.activeElement).toBe(television ? second:first);
    const input=screen.getByLabelText("Search"); input.focus();fireEvent.keyDown(input,{key:"ArrowLeft"});
    expect(input).toHaveFocus();
  });
  it("traverses a narrow TV's scrollable menu before the account button", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter initialEntries={["/player"]}>
      <BrowseNavigationSupport />
      <nav className="nav-list" style={{ flexDirection: "row", overflowX: "auto" }}>
        <a href="/player">Home</a>
        <a href="/player/settings">Settings</a>
      </nav>
      <button>Account</button>
    </MemoryRouter>);
    const home = screen.getByRole("link", { name: "Home" });
    const settings = screen.getByRole("link", { name: "Settings" });
    const account = screen.getByRole("button", { name: "Account" });
    place(home, 0, 0);
    place(account, 125, 0);
    place(settings, 240, 0);
    home.focus();
    fireEvent.keyDown(home, { key: "ArrowRight" });
    expect(settings).toHaveFocus();
  });

  it("keeps Left and Right on the active TV shelf and reveals clipped cards", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport />
      <aside className="sidebar"><nav className="nav-list" style={{ flexDirection: "column" }}>
        <a href="/player" aria-current="page">Home</a>
      </nav></aside>
      <div data-browse-rail="Titles" style={{ overflowX: "auto", width: 150 }}>
        <button>First</button><button>Clipped</button>
      </div>
      <button>Outside shelf</button>
    </MemoryRouter>);
    const home = screen.getByRole("link", { name: "Home" });
    const [first, clipped, outside] = screen.getAllByRole("button");
    place(first, 150, 0);
    place(clipped, 340, 0);
    place(outside, 270, 0, 40);
    clipped.scrollIntoView = vi.fn();

    first.focus();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(clipped).toHaveFocus();
    expect(clipped.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    expect(fireEvent.keyDown(clipped, { key: "ArrowRight" })).toBe(false);
    expect(clipped).toHaveFocus();
    fireEvent.keyDown(clipped, { key: "ArrowLeft" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "ArrowLeft" });
    expect(home).toHaveFocus();
  });

  it("moves from Play to the nearest tab and back, even with a closer diagonal action", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport/><section className="title-preview title-page">
      <div className="preview-actions"><button>Play</button><button>Trailer</button></div>
      <div className="preview-tabs"><button>Episodes</button><button>Details</button></div>
      <button>Episode 1</button>
    </section></MemoryRouter>);
    const [play, trailer, episodes, details, firstEpisode] = screen.getAllByRole("button");
    place(play, 0, 0); place(trailer, 130, 4); place(episodes, 10, 170); place(details, 140, 170); place(firstEpisode, 0, 260);
    play.focus();
    fireEvent.keyDown(play, {key: "ArrowDown"});
    expect(episodes).toHaveFocus();
    fireEvent.keyDown(episodes, {key: "ArrowUp"});
    expect(play).toHaveFocus();
  });

  it("reaches every wrapped action line and returns from the tabs to the action it left", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport/><section className="title-preview title-page">
      <div className="preview-actions"><button className="primary-button">Resume</button><button>From beginning</button>
        <button>Trailer</button><button>My List</button></div>
      <div className="preview-tabs"><button>Related</button><button>Details</button></div>
    </section></MemoryRouter>);
    const [resume,beginning,trailer,list,related,details] = screen.getAllByRole("button");
    place(resume,124,0); place(beginning,244,0); place(trailer,124,70); place(list,244,70);
    place(related,0,150); place(details,126,150);
    resume.focus(); fireEvent.keyDown(resume,{key:"ArrowDown"}); expect(trailer).toHaveFocus();
    fireEvent.keyDown(trailer,{key:"ArrowUp"}); expect(resume).toHaveFocus();
    beginning.focus(); fireEvent.keyDown(beginning,{key:"ArrowDown"}); expect(list).toHaveFocus();
    trailer.focus(); fireEvent.keyDown(trailer,{key:"ArrowDown"}); expect(details).toHaveFocus();
    fireEvent.keyDown(details,{key:"ArrowUp"}); expect(trailer).toHaveFocus();
    list.focus(); fireEvent.keyDown(list,{key:"ArrowDown"}); expect(details).toHaveFocus();
    fireEvent.keyDown(details,{key:"ArrowUp"}); expect(list).toHaveFocus();
    related.focus(); fireEvent.keyDown(related,{key:"ArrowUp"}); expect(resume).toHaveFocus();
  });

  it("stops at the version in use between a film's actions and its tabs", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport/><section className="title-preview title-page">
      <div className="preview-actions"><button className="primary-button">Play</button><button>My List</button></div>
      <div className="version-list"><button aria-pressed="false">Automatic</button><button aria-pressed="true">4K</button><button aria-pressed="false">720p</button></div>
      <div className="preview-tabs"><button>Related</button><button>Details</button></div>
    </section></MemoryRouter>);
    const [play,list,automatic,chosen,wrapped,related] = screen.getAllByRole("button");
    place(play,124,0); place(list,244,0); place(automatic,0,80); place(chosen,130,80); place(wrapped,0,150);
    place(related,0,230); place(screen.getByText("Details"),126,230);
    list.focus(); fireEvent.keyDown(list,{key:"ArrowDown"}); expect(chosen).toHaveFocus();
    fireEvent.keyDown(chosen,{key:"ArrowLeft"}); expect(automatic).toHaveFocus();
    fireEvent.keyDown(automatic,{key:"ArrowDown"}); expect(wrapped).toHaveFocus();
    fireEvent.keyDown(wrapped,{key:"ArrowDown"}); expect(related).toHaveFocus();
    fireEvent.keyDown(related,{key:"ArrowUp"}); expect(chosen).toHaveFocus();
    fireEvent.keyDown(chosen,{key:"ArrowUp"}); expect(list).toHaveFocus();
  });

  it("keeps vertical library navigation in its column beside the alphabet index", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter><BrowseNavigationSupport/><div className="expandable-grid">
      <button>A</button><button>B</button><button>C</button><button>D</button>
    </div><nav><button>G</button></nav></MemoryRouter>);
    const [a,b,c,d,index] = screen.getAllByRole("button");
    place(a,0,0,100,130); place(b,120,0,100,115); place(c,0,160,100,130); place(d,120,160,100,130);
    place(index,400,131,30,25);
    d.scrollIntoView = vi.fn();
    b.focus(); fireEvent.keyDown(b, {key:"ArrowDown"}); expect(d).toHaveFocus();
    expect(d.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    place(d,116,156,108,138);
    fireEvent.keyDown(d, {key:"ArrowUp"}); expect(b).toHaveFocus();
  });

  it("opens the TV rail on the selected route, reaches Account, and returns to Search", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter initialEntries={["/player/discover"]}><BrowseNavigationSupport/>
      <aside className="sidebar"><details className="browse-profile"><summary>Account</summary><button>Manage</button></details>
        <nav className="nav-list" style={{flexDirection:"column"}}><a href="/player/discover" aria-current="page">Search</a><a href="/player">Home</a></nav>
      </aside><main id="browse-content"><input type="search"/><button>Result</button></main>
    </MemoryRouter>);
    const account = screen.getByText("Account"), search = screen.getByRole("link", {name:"Search"});
    const home = screen.getByRole("link", {name:"Home"}), result = screen.getByRole("button", {name:"Result"});
    const input = screen.getByRole("searchbox");
    place(account,0,0); place(search,0,70); place(home,0,140); place(input,150,0); place(result,150,140);
    result.focus();
    fireEvent.keyDown(result, {key:"ArrowLeft"});
    expect(search).toHaveFocus();
    fireEvent.keyDown(search, {key:"ArrowUp"});
    expect(account).toHaveFocus();
    fireEvent.keyDown(account, {key:"ArrowRight"});
    expect(input).toHaveFocus();
  });

  it("returns the Android TV remote to the top control without selecting the skip link", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    render(<MemoryRouter initialEntries={["/player"]}>
      <BrowseNavigationSupport />
      <a className="browse-skip-link" href="#browse-content">Skip to content</a>
      <button>Top</button>
      <main id="browse-content" tabIndex={-1}><button>Lower</button></main>
    </MemoryRouter>);
    const skip = screen.getByRole("link", { name: "Skip to content" });
    const top = screen.getByRole("button", { name: "Top" });
    const lower = screen.getByRole("button", { name: "Lower" });
    place(skip, 0, -80);
    place(top, 0, 0);
    place(lower, 0, 120);

    // The skip link is the first DOM control even when the remote starts on the body.
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    expect(top).toHaveFocus();
    fireEvent.keyDown(top, { key: "ArrowDown" });
    expect(lower).toHaveFocus();
    fireEvent.keyDown(lower, { key: "ArrowUp" });
    expect(top).toHaveFocus();

    // Leave default scrolling intact and reject the WebView's fallback focus.
    expect(fireEvent.keyDown(top, { key: "ArrowUp" })).toBe(true);
    skip.focus();
    expect(top).toHaveFocus();

    fireEvent.keyDown(top, { key: "ArrowUp" });
    await userEvent.tab({shift: true});
    expect(skip).toHaveFocus();
    expect(skip).toHaveAttribute("href", "#browse-content");
  });
});

describe("remote on whole pages", () => {
  const tv = () => vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");

  it("scrolls TV Home's own column right back to the top", () => {
    const main = document.createElement("main"), play = document.createElement("button");
    main.id = "browse-content"; main.style.overflowY = "auto"; main.append(play); document.body.append(main);
    place(main, 0, 0, 960, 500); place(play, 100, 120);
    main.scrollTop = 80;
    revealFocused(play);
    expect(main.scrollTop).toBe(0);
    main.remove();
  });

  it("puts focus on Play once a page has loaded, without the system keyboard covering it", async () => {
    tv();
    const page = (ready: boolean) => <MemoryRouter><main id="browse-content" tabIndex={-1}>
      <input type="search" aria-label="Search" />{ready && <button className="primary-button">Play</button>}</main><BrowseContentFocus /></MemoryRouter>;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, width: 50, height: 20, right: 50, bottom: 20, x: 0, y: 0, toJSON: () => ({}) });
    const view = render(<><button autoFocus>Before</button></>);
    view.rerender(page(false));
    document.getElementById("browse-content")!.focus();
    view.rerender(page(true));
    await waitFor(() => expect(screen.getByRole("button", { name: "Play" })).toHaveFocus());
  });

  it("crosses between settings sections and their panel, whose rows don't line up", () => {
    tv();
    render(<MemoryRouter><BrowseNavigationSupport /><div className="mobile-settings">
      <nav className="settings-sections"><button aria-pressed>Playback</button><button>Server</button></nav>
      <div className="settings-content"><button>Autoplay</button><button>Quality</button></div></div></MemoryRouter>);
    const [playback, server, autoplay, quality] = screen.getAllByRole("button");
    place(playback, 0, 0); place(server, 0, 70); place(autoplay, 600, 100); place(quality, 300, 260);
    playback.focus();
    for (const [key, expected] of [["ArrowRight", autoplay], ["ArrowDown", quality], ["ArrowDown", quality], ["ArrowLeft", playback], ["ArrowDown", server]] as const) {
      fireEvent.keyDown(document.activeElement!, { key }); expect(expected).toHaveFocus();
    }
  });

  it("goes from an episode to its own tick, not to a shorter neighbour's", () => {
    tv();
    render(<MemoryRouter><BrowseNavigationSupport />{[1, 2].map(n => <article className="episode-card" key={n}><button>Play {n}</button><button>Tick {n}</button></article>)}</MemoryRouter>);
    const [play, tick, nextPlay, nextTick] = screen.getAllByRole("button");
    place(play, 0, 0, 400, 200); place(tick, 0, 280, 40, 40); place(nextPlay, 420, 0, 400, 200); place(nextTick, 420, 240, 40, 40);
    play.focus();
    fireEvent.keyDown(play, { key: "ArrowDown" });
    expect(tick).toHaveFocus();
  });

  it("leaves the search keyboard to the right, even when nothing there is level with the key", () => {
    tv();
    render(<MemoryRouter><BrowseNavigationSupport /><main id="browse-content"><div className="tv-keyboard"><button>A</button><button>B</button></div><button>Ask</button></main></MemoryRouter>);
    const [a, b, ask] = screen.getAllByRole("button");
    place(a, 0, 0); place(b, 110, 0); place(ask, 600, 460);
    a.focus();
    for (const expected of [b, ask]) { fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" }); expect(expected).toHaveFocus(); }
  });

  it("moves between cards with the arrow keys on a desktop, and leaves other controls alone", () => {
    render(<MemoryRouter><BrowseNavigationSupport /><main id="browse-content"><div data-browse-rail="Movies"><a className="browse-title" href="#a">A</a><a className="browse-title" href="#b">B</a></div><button>Filter</button></main></MemoryRouter>);
    const [a, b] = screen.getAllByRole("link"), filter = screen.getByRole("button");
    place(a, 0, 0); place(b, 120, 0); place(filter, 240, 0);
    a.focus(); fireEvent.keyDown(a, { key: "ArrowRight" });
    expect(b).toHaveFocus();
    filter.focus(); fireEvent.keyDown(filter, { key: "ArrowLeft" });
    expect(filter).toHaveFocus();
  });
});
