import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { OtherLibraryVideos } from "./other-library-videos";

const graph = vi.hoisted(() => ({
  query: vi.fn(), add: vi.fn(), remove: vi.fn(), refresh: vi.fn(),
}));

vi.mock("urql", () => ({
  useQuery: graph.query,
  useMutation: (query: string) => [{ fetching: false }, query.includes("Remove") ? graph.remove : graph.add],
}));

afterEach(() => { cleanup(); vi.resetAllMocks(); });

it("adds a titled link to the selected library and refreshes its saved list", async () => {
  const rootId = "other-library";
  graph.query.mockReturnValue([{ data: { libraryExternalVideos: [] } }, graph.refresh]);
  graph.add.mockResolvedValue({ data: { addLibraryYoutubeVideo: { id: "M7lc1UVf-VE" } } });
  const { rerender } = render(<OtherLibraryVideos rootId={rootId} />);
  const url = "https://www.youtube.com/watch?v=M7lc1UVf-VE";

  fireEvent.change(screen.getByLabelText("Video title (optional)"), { target: { value: "Test video" } });
  fireEvent.change(screen.getByLabelText("YouTube video URL"), { target: { value: url } });
  fireEvent.click(screen.getByRole("button", { name: "Add YouTube video" }));
  await waitFor(() => expect(graph.refresh).toHaveBeenCalledWith({ requestPolicy: "network-only" }));
  expect(graph.add).toHaveBeenCalledWith({ rootId, title: "Test video", url });

  graph.query.mockReturnValue([{ data: { libraryExternalVideos: [{ id: "M7lc1UVf-VE", title: "Test video", url }] } }, graph.refresh]);
  rerender(<OtherLibraryVideos rootId={rootId} />);
  expect(screen.getByRole("link", { name: "Test video" })).toHaveAttribute("href", url);

  graph.remove.mockResolvedValue({ data: { removeLibraryYoutubeVideo: true } });
  fireEvent.click(screen.getByRole("button", { name: "Remove Test video" }));
  await waitFor(() => expect(graph.refresh).toHaveBeenCalledTimes(2));
  expect(graph.remove).toHaveBeenCalledWith({ rootId, videoId: "M7lc1UVf-VE" });
});

it("adds a video with just a URL and shows the saved provider metadata", async () => {
  const rootId = "youtube-library";
  const url = "https://www.youtube.com/watch?v=M7lc1UVf-VE";
  const thumbnailUrl = "https://i.ytimg.com/vi/M7lc1UVf-VE/hqdefault.jpg";
  graph.query.mockReturnValue([{ data: { libraryExternalVideos: [] } }, graph.refresh]);
  graph.add.mockResolvedValue({ data: { addLibraryYoutubeVideo: { id: "M7lc1UVf-VE" } } });
  const { rerender, container } = render(<OtherLibraryVideos rootId={rootId} />);

  fireEvent.change(screen.getByLabelText("YouTube video URL"), { target: { value: url } });
  fireEvent.click(screen.getByRole("button", { name: "Add YouTube video" }));
  await waitFor(() => expect(graph.refresh).toHaveBeenCalled());
  expect(graph.add).toHaveBeenCalledWith({ rootId, url });

  graph.query.mockReturnValue([{ data: { libraryExternalVideos: [{
    id: "M7lc1UVf-VE", title: "Provider title", url, thumbnailUrl, channel: "Creator channel",
  }] } }, graph.refresh]);
  rerender(<OtherLibraryVideos rootId={rootId} />);
  expect(screen.getByText("Provider title")).toBeVisible();
  expect(screen.getByText("Creator channel")).toBeVisible();
  const image = container.querySelector("img")!;
  expect(image).toHaveAttribute("src", thumbnailUrl);
  fireEvent.error(image);
  expect(container.querySelector("img")).toBeNull();
});
