import { useState } from "react";
import { useMutation, useQuery } from "urql";
import { Panel } from "../ui";

type ExternalVideo = { id: string; title: string; url: string };

const LIST = `query OtherLibraryVideos($rootId: String!) {
  libraryExternalVideos(rootId: $rootId) { id title url }
}`;
const ADD = `mutation AddOtherLibraryVideo($rootId: String!, $title: String!, $url: String!) {
  addLibraryYoutubeVideo(rootId: $rootId, title: $title, url: $url) { id }
}`;
const REMOVE = `mutation RemoveOtherLibraryVideo($rootId: String!, $videoId: String!) {
  removeLibraryYoutubeVideo(rootId: $rootId, videoId: $videoId)
}`;

export function OtherLibraryVideos({ rootId }: { rootId: string }) {
  const [title, setTitle] = useState("");
  const [url, setUrl] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [result, refresh] = useQuery<{ libraryExternalVideos: ExternalVideo[] }>({
    query: LIST, variables: { rootId }, requestPolicy: "network-only",
  });
  const [addState, add] = useMutation<{ addLibraryYoutubeVideo: { id: string } }>(ADD);
  const [removeState, remove] = useMutation<{ removeLibraryYoutubeVideo: boolean }>(REMOVE);
  const pending = addState.fetching || removeState.fetching;
  const videos = result.data?.libraryExternalVideos ?? [];

  return (
    <Panel title="YouTube videos">
      <p className="muted-copy">Save individual video links in this library. Playback opens on YouTube.</p>
      <form className="stack" onSubmit={async (event) => {
        event.preventDefault();
        if (pending || !title.trim() || !url.trim()) return;
        setProblem(null);
        const response = await add({ rootId, title: title.trim(), url: url.trim() });
        if (response.error || !response.data?.addLibraryYoutubeVideo) {
          setProblem(response.error?.message ?? "Could not add the YouTube video.");
          return;
        }
        setTitle(""); setUrl("");
        refresh({ requestPolicy: "network-only" });
      }}>
        <fieldset className="dialog-fields" disabled={pending}>
          <label>Video title<input required maxLength={160} value={title} onChange={(event) => setTitle(event.target.value)} /></label>
          <label>YouTube video URL<input required type="url" placeholder="https://www.youtube.com/watch?v=…" value={url} onChange={(event) => setUrl(event.target.value)} /></label>
        </fieldset>
        <button className="primary-button" type="submit" disabled={pending || !title.trim() || !url.trim()}>Add YouTube video</button>
      </form>
      {(problem || result.error) && <p className="error-card" role="alert">{problem ?? result.error?.message}</p>}
      {!result.fetching && !result.error && videos.length === 0 && <p className="muted-copy">No YouTube videos added yet.</p>}
      {videos.length > 0 && <ul className="stack" aria-label="Saved YouTube videos">
        {videos.map((video) => <li key={video.id}>
          <a href={video.url} target="_blank" rel="noreferrer">{video.title}</a>{" "}
          <button type="button" className="secondary-button" disabled={pending} aria-label={`Remove ${video.title}`} onClick={async () => {
            setProblem(null);
            const response = await remove({ rootId, videoId: video.id });
            if (response.error || !response.data?.removeLibraryYoutubeVideo) {
              setProblem(response.error?.message ?? "Could not remove the YouTube video.");
            }
            refresh({ requestPolicy: "network-only" });
          }}>Remove</button>
        </li>)}
      </ul>}
    </Panel>
  );
}
