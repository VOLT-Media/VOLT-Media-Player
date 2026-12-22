import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import { DEFAULT_AUTH } from "@volt/web-foundation";
import { MusicPage } from "./music-page";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); localStorage.clear(); });

/** Music opens on Home, so albums are opened from there. */
async function openAlbum(name: string) {
  const collection = within(await screen.findByRole("region", { name: "Music collection" }));
  fireEvent.click(await collection.findByRole("button", { name }));
}

it.each([["Android TV", false], ["Windows NT 10.0", true]])("keeps music controls available with the appropriate volume controls on %s", async (userAgent, hasVolume) => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
  const tracks = [{ id: "one", title: "One", durationMs: 60_000, streamUrl: "/music/one" }];
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({
    data: { musicAlbums: [{ id: "album", title: "Album", artist: "Artist", tracks }] },
  })));
  render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  await openAlbum("Album Artist");
  fireEvent.click(await screen.findByRole("button", { name: "▶ Play album" }));

  const transport = within(screen.getByRole("complementary", { name: "Music player" }));
  expect(transport.getByRole("button", { name: /^(Play|Pause)$/ })).toBeEnabled();
  expect(transport.getByRole("slider", { name: "Seek" })).toBeEnabled();
  expect(transport.getByRole("button", { name: "Queue" })).toBeEnabled();
  if (hasVolume) {
    expect(transport.getByRole("slider", { name: "Volume" })).toBeEnabled();
    expect(transport.getByRole("button", { name: "Mute" })).toBeEnabled();
  } else {
    expect(transport.queryByRole("slider", { name: "Volume" })).toBeNull();
    expect(transport.queryByRole("button", { name: "Mute" })).toBeNull();
  }
});

it("queues the first track without playing and lets the listener start it from Up next", async () => {
  const tracks = ["One", "Two"].map(title => ({
    id: title, title, artist: "Artist", durationMs: 60_000, streamUrl: `/music/${title}`,
    format: "FLAC", bitrateKbps: null, lyrics: null,
  }));
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({
    data: { musicAlbums: [{ id: "album", title: "Album", artist: "Artist", tracks }] },
  })));
  const view = render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  await openAlbum("Album Artist");
  fireEvent.click(await screen.findByRole("button", { name: "Add Two to queue" }));
  expect(view.container.querySelector("audio")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Queue" }));
  const upcoming = within(screen.getByRole("complementary", { name: "Up next" }));
  fireEvent.click(upcoming.getByRole("button", { name: /Two/ }));
  expect(view.container.querySelector("audio")).toHaveAttribute("src", "/music/Two");
});

it("browses by artist and album without interrupting the current queue", async () => {
  const albums = ["North", "South"].map((title, i) => ({
    id: title, title, artist: `Artist ${i}`, artworkUrl: null,
    tracks: ["A","B"].map(letter => ({
      id: title+letter, title: title+letter, artist: `Artist ${i}`, durationMs: 60000,
      streamUrl: "/music/"+title+letter, format: "FLAC", bitrateKbps: null, lyrics: null,
    })),
  }));
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({data:{musicAlbums:albums}})));
  const view = render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH}/></MemoryRouter>);
  await openAlbum("North Artist 0");
  fireEvent.click(await screen.findByRole("button", {name:"▶ Play album"}));
  const media = view.container.querySelector("audio");
  const nav = screen.getByRole("navigation",{name:"Music library"});
  fireEvent.click(within(nav).getByRole("button",{name:"Artists"}));
  fireEvent.click(screen.getByRole("button",{name:"Artist 1"}));
  fireEvent.click(screen.getByRole("button",{name:"South Artist 1"}));
  expect(screen.getByRole("heading",{name:"South"})).toBeVisible();
  expect(view.container.querySelector("audio")).toBe(media);
  expect(media).toHaveAttribute("src","/music/NorthA");
  const upcoming = within(screen.getByRole("complementary",{name:"Up next"}));
  expect(upcoming.getByText("NorthB")).toBeVisible();
  fireEvent.click(upcoming.getByRole("button",{name:"Clear"}));
  expect(upcoming.getByText("Your queue is empty.")).toBeVisible();
});

it("reloads an empty catalog when the listener returns to Music after a scan", async () => {
  const album = { id: "album", title: "Singles", artist: "Witt Lowry", tracks: [] };
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ data: { musicAlbums: [] } }))
    .mockResolvedValueOnce(Response.json({ data: { musicAlbums: [album] } }));
  vi.stubGlobal("fetch", fetch);
  const page = (visible: boolean) => <MemoryRouter><MusicPage auth={DEFAULT_AUTH} visible={visible} /></MemoryRouter>;
  const view = render(page(true));
  expect(await screen.findByText("Your music library is empty")).toBeVisible();
  view.rerender(page(false));
  view.rerender(page(true));
  expect(await screen.findByRole("button", { name: "Singles Witt Lowry" })).toBeVisible();
});

it("loads albums on demand, keeps playback across browsing, and saves only track IDs to playlists", async () => {
  const tracks = ["One","Two","Three","Four"].map((title,index) => ({
    id:String(index), title, artist:"Artist", durationMs:90000, format:"FLAC", bitrateKbps:800,
    lyrics:index === 0 ? "Song lyrics" : null, streamUrl:"/media/test?grant=private-"+index
  }));
  const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify({data:{musicAlbums:[{id:"album",title:"Album",artist:"Artist",tracks}]}})));
  vi.stubGlobal("fetch",fetch);
  const page = (visible:boolean) => <MemoryRouter><MusicPage auth={DEFAULT_AUTH} visible={visible}/></MemoryRouter>;
  const view = render(page(false));
  expect(fetch).not.toHaveBeenCalled();
  view.rerender(page(true));
  await openAlbum("Album Artist");
  fireEvent.click(await screen.findByRole("button",{name:"▶ Play album"}));
  const audio = view.container.querySelector("audio");
  expect(audio).toHaveAttribute("src",tracks[0].streamUrl);
  fireEvent.click(screen.getByRole("button",{name:"Like track"}));
  fireEvent.click(screen.getByRole("button",{name:/New playlist/}));
  fireEvent.change(screen.getByLabelText("Save queue as playlist"),{target:{value:"Drive"}});
  fireEvent.click(screen.getByRole("button",{name:"Save playlist"}));
  expect(localStorage.getItem("volt.music.v1/undefined")).not.toContain("private");
  fireEvent.click(screen.getByRole("button",{name:"Repeat off"}));
  fireEvent.click(screen.getByRole("button",{name:"Repeat all"}));
  expect(audio).toHaveAttribute("loop");
  view.rerender(page(false));
  expect(view.container.querySelector("audio")).toBe(audio);
  expect(screen.getByRole("link",{name:"Open music"})).toHaveAttribute("href","/player/music");
  view.rerender(page(true));
  expect(screen.getByRole("button",{name:"Play Drive"})).toBeVisible();
});

it("returns from an album to the list it was opened from", async () => {
  const albums = ["North", "South"].map(title => ({ id: title, title, artist: "Artist", artworkUrl: null, tracks: [] }));
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({ data: { musicAlbums: albums } })));
  function Back() { const navigate = useNavigate(); return <button onClick={() => navigate(-1)}>Back</button>; }
  render(<MemoryRouter initialEntries={["/player/music"]}><MusicPage auth={DEFAULT_AUTH} /><Back /></MemoryRouter>);
  fireEvent.click(await screen.findByRole("button", { name: "Albums" }));
  fireEvent.click(within(screen.getByRole("region", { name: "Music collection" })).getByRole("button", { name: /South/ }));
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("South");
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Albums");
});

const shelf = (...albums: [title: string, durationsMs: number[]][]) => vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({ data: {
  musicAlbums: albums.map(([title, durations]) => ({ id: title, title, artist: "Artist", artworkUrl: null, tracks: durations.map((durationMs, index) => ({
    id: `${title}${index}`, title: `${title} ${index + 1}`, artist: "Artist", durationMs, streamUrl: `/music/${title}${index}`, format: "FLAC", bitrateKbps: null, lyrics: null,
  })) })),
} })));

it("opens on Home, returns there from an album, and names nothing in the bar until something plays", async () => {
  shelf(["North", [60_000]], ["South", [60_000]]);
  function Back() { const navigate = useNavigate(); return <button onClick={() => navigate(-1)}>Back</button>; }
  render(<MemoryRouter initialEntries={["/player/music"]}><MusicPage auth={DEFAULT_AUTH} /><Back /></MemoryRouter>);
  const bar = () => within(screen.getByRole("complementary", { name: "Music player" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Your music" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Home" })).toHaveAttribute("aria-current", "page");
  expect(bar().getByText("No track selected")).toBeVisible();
  expect(bar().queryByText("Artist")).toBeNull();
  expect(bar().getByRole("button", { name: "Play" })).toBeDisabled();
  await openAlbum("South Artist");
  expect(screen.getByRole("heading", { level: 1, name: "South" })).toBeVisible();
  expect(bar().queryByText("South")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "▶ Play album" }));
  expect(bar().getByText("South 1")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { level: 1, name: "Your music" })).toBeVisible();
  expect(bar().getByText("South 1")).toBeVisible();
});

it.each([["45 sec", [20_000, 25_000]], ["1 min", [59_800]], ["2 min", [60_000, 45_000]]])("says an album lasts %s", async (length, durations) => {
  shelf(["North", durations]);
  render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  await openAlbum("North Artist");
  expect(screen.getByText(length)).toBeVisible();
});

it("shows Home when the album in the address has left the library", async () => {
  shelf(["North", [60_000]]);
  render(<MemoryRouter initialEntries={[{ pathname: "/player/music", state: { music: { section: "Album", album: "gone" } } }]}><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  expect(await screen.findByRole("heading", { level: 1, name: "Your music" })).toBeVisible();
});

it("gives the TV remote the first album on Home and Play inside an album", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
  shelf(["North", [60_000]], ["South", [60_000]]);
  const { container } = render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  await screen.findByRole("button", { name: "North Artist" });
  const primary = () => container.querySelector("[data-tv-primary]");
  expect(primary()).toBe(screen.getByRole("button", { name: "North Artist" }));
  await openAlbum("North Artist");
  expect(primary()).toBe(screen.getByRole("button", { name: "▶ Play album" }));
});

it("shows no music bar on a phone until there is something to play", async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  shelf(["North", [60_000]]);
  render(<MemoryRouter><MusicPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  await openAlbum("North Artist");
  expect(screen.queryByRole("complementary", { name: "Music player" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Add North 1 to queue" }));
  expect(within(screen.getByRole("complementary", { name: "Music player" })).getByRole("button", { name: "Play" })).toBeEnabled();
});
