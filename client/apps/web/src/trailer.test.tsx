import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TrailerButton, TrailerDialog } from "./trailer";
import type { VoltRuntimeLike } from "./runtime/module";
const makeRuntime = (prepareTrailer: unknown) => ({prepareTrailer} as VoltRuntimeLike);
describe("local trailers", () => {
  afterEach(() => { cleanup();vi.useRealTimers();vi.restoreAllMocks(); });
  it("prepares before the click, then plays only Volt's local video and returns focus", async () => {
    const prepareTrailer = vi.fn().mockResolvedValue({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4",provider:"TMDB"}});
    const {container} = render(<TrailerButton runtime={makeRuntime(prepareTrailer)} titleRef="movie:one" title="Example" />);
    const button = await screen.findByRole("button",{name:"Trailer"});
    expect(prepareTrailer).toHaveBeenCalledTimes(1);
    expect(document.querySelector("video")).toBeNull();
    fireEvent.click(button);
    await waitFor(() => expect(document.querySelector("video")).toHaveAttribute("src","/media/trailers/test/trailer.mp4"));
    expect(document.querySelector("video")).toHaveAttribute("controls");
    expect(prepareTrailer).toHaveBeenCalledWith("movie:one");expect(document.querySelector("iframe")).toBeNull();expect(container.querySelector("a")).toBeNull();
    fireEvent.keyDown(screen.getByRole("dialog"),{key:"Escape"}); expect(screen.queryByRole("dialog")).toBeNull();expect(button).toHaveFocus();
  });
  it("lets a TV remote play, seek, pause, and close a trailer without native controls", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    const prepareTrailer = vi.fn().mockResolvedValue({ prepareTrailer: { state: "READY", streamUrl: "/media/trailers/test/trailer.mp4" } });
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    render(<TrailerButton runtime={makeRuntime(prepareTrailer)} titleRef="movie:one" title="Example" />);
    const trigger = await screen.findByRole("button", { name: "Trailer" });
    fireEvent.click(trigger);
    const transport = await screen.findByRole("button", { name: "Play trailer" });
    const close = screen.getByRole("button", { name: "Close trailer" });
    const video = document.querySelector("video")!;
    expect(video).not.toHaveAttribute("controls");
    expect(close).toHaveFocus();
    fireEvent.keyDown(close, { key: "ArrowDown" });
    expect(transport).toHaveFocus();
    fireEvent.click(transport);
    expect(play).toHaveBeenCalledOnce();

    vi.spyOn(video, "paused", "get").mockReturnValue(false);
    vi.spyOn(video, "duration", "get").mockReturnValue(60);
    fireEvent.playing(video);
    fireEvent.keyDown(transport, { key: "ArrowRight" });
    expect(video.currentTime).toBe(10);
    fireEvent.click(screen.getByRole("button", { name: "Pause trailer" }));
    expect(pause).toHaveBeenCalledOnce();
    fireEvent.keyDown(transport, { key: "BrowserBack" });
    expect(trigger).toHaveFocus();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("does not offer playback until hydration succeeds and cancels background polling on close", async () => {
    vi.useFakeTimers();
    const prepareTrailer = vi.fn().mockResolvedValue({prepareTrailer:{state:"PREPARING"}});
    const {unmount} = render(<TrailerButton runtime={makeRuntime(prepareTrailer)} titleRef="movie:one" title="Example" />);
    await act(async () => {});
    expect(screen.getByRole("button",{name:"Preparing trailer…"})).toBeDisabled();
    fireEvent.click(screen.getByRole("button")); expect(screen.queryByRole("dialog")).toBeNull();
    prepareTrailer.mockResolvedValue({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}});
    await act(async () => {await vi.advanceTimersByTimeAsync(1500);});
    expect(screen.getByRole("button",{name:"Trailer"})).toBeEnabled();
    unmount(); await act(async () => {await vi.advanceTimersByTimeAsync(5000);});
    expect(prepareTrailer).toHaveBeenCalledTimes(2);
  });
  it("hides the trailer button for titles without a trailer", async () => {
    const prepare = vi.fn().mockResolvedValue({prepareTrailer:{state:"UNAVAILABLE"}});
    render(<TrailerButton runtime={makeRuntime(prepare)} titleRef="movie:none" title="Unavailable" />);
    await waitFor(() => expect(prepare).toHaveBeenCalled());
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("offers a retry after a transient request error", async () => {
    const prepareTrailer=vi.fn().mockRejectedValueOnce(new Error("Offline")).mockResolvedValue({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}});
    render(<TrailerButton runtime={makeRuntime(prepareTrailer)} titleRef="movie:one" title="Example" />);
    fireEvent.click(await screen.findByRole("button",{name:"Retry trailer"}));
    expect(await screen.findByRole("button",{name:"Trailer"})).toBeEnabled();
  });
  it("shows preparation progress and starts promptly when the local file becomes ready", async () => {
    vi.useFakeTimers();
    const prepareTrailer = vi.fn()
      .mockResolvedValueOnce({prepareTrailer:{state:"PREPARING",message:"Downloading the trailer to Volt…"}})
      .mockResolvedValueOnce({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}});
    const {unmount} = render(<TrailerDialog runtime={makeRuntime(prepareTrailer)} titleRef="movie:one" title="Example" onClose={() => {}} />);
    await act(async () => {});
    expect(screen.getByRole("status")).toHaveTextContent("Downloading the trailer to Volt");
    await act(async () => {await vi.advanceTimersByTimeAsync(749);});
    expect(prepareTrailer).toHaveBeenCalledTimes(1);
    await act(async () => {await vi.advanceTimersByTimeAsync(1);});
    expect(document.querySelector("video")).toHaveAttribute("src","/media/trailers/test/trailer.mp4");
    unmount();
    await act(async () => {await vi.advanceTimersByTimeAsync(5000);});
    expect(prepareTrailer).toHaveBeenCalledTimes(2);
  });
  it("shows a helpful unavailable state without falling through to provider URLs", async () => {
    render(<TrailerDialog runtime={makeRuntime(vi.fn().mockResolvedValue({prepareTrailer:{state:"UNAVAILABLE",message:"No official trailer is available."}}))} titleRef="series:two" title="Example" onClose={() => {}} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("No official trailer");expect(document.querySelector("video,iframe,a")).toBeNull();
  });
  it("ignores a response after close", async () => {
    let resolve!: (value: unknown) => void;
    const request = new Promise(r => {resolve=r;});
    const {unmount} = render(<TrailerDialog runtime={makeRuntime(vi.fn().mockReturnValue(request))} titleRef="movie:one" title="Example" onClose={() => {}} />);
    unmount();await act(async () => resolve({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/test/trailer.mp4"}}));expect(document.querySelector("video")).toBeNull();
  });
  it("clears the previous title's video while preparing a new selection", async () => {
    const prepareTrailer = vi.fn().mockResolvedValueOnce({prepareTrailer:{state:"READY",streamUrl:"/media/trailers/first/trailer.mp4"}}).mockImplementationOnce(() => new Promise(() => {}));
    const runtime = makeRuntime(prepareTrailer);
    const {rerender} = render(<TrailerDialog runtime={runtime} titleRef="movie:one" title="First" onClose={() => {}} />);
    await waitFor(() => expect(document.querySelector("video")).not.toBeNull());
    rerender(<TrailerDialog runtime={runtime} titleRef="movie:two" title="Second" onClose={() => {}} />);
    await waitFor(() => expect(document.querySelector("video")).toBeNull());
    expect(screen.getByRole("dialog",{name:"Second trailer"})).toBeInTheDocument();
  });
  it.each([461,10009])("closes the TV trailer before Back reaches the browse panel (%s)", async keyCode => {
    vi.spyOn(navigator,"userAgent","get").mockReturnValue("Mozilla/5.0 VIDAA SmartTV");
    const onClose=vi.fn();const background=vi.fn();
    render(<div onKeyDown={background}><TrailerDialog runtime={makeRuntime(vi.fn().mockResolvedValue({prepareTrailer:{state:"UNAVAILABLE",message:"Unavailable"}}))} titleRef="movie:one" title="Example" onClose={onClose} /></div>);
    await screen.findByRole("alert");
    fireEvent.keyDown(screen.getByRole("dialog"),{key:"Unidentified",keyCode});
    expect(onClose).toHaveBeenCalledOnce();expect(background).not.toHaveBeenCalled();vi.restoreAllMocks();
  });

});
