import { t } from "@volt/web-foundation";
import { useState } from "react";
import { useMutation, useQuery } from "urql";
import type { LibraryExternalVideo } from "@volt/web-foundation";
import { Panel } from "../ui";

const LIST = `query OtherLibraryVideos($rootId: String!) {
  libraryExternalVideos(rootId: $rootId) { id title url channel thumbnailUrl }
}`;
const ADD = `mutation AddOtherLibraryVideo($rootId: String!, $title: String, $url: String!) {
  addLibraryYoutubeVideo(rootId: $rootId, title: $title, url: $url) { id }
}`;
const REMOVE = `mutation RemoveOtherLibraryVideo($rootId: String!, $videoId: String!) {
  removeLibraryYoutubeVideo(rootId: $rootId, videoId: $videoId)
}`;

function VideoThumbnail({ url }: { url?: string | null }) {
  const [failed, setFailed] = useState(false);
  return <span className="saved-video-thumbnail" aria-hidden="true">
    {url && !failed
      ? <img src={url} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setFailed(true)} />
      : <span>▶</span>}
  </span>;
}

export function OtherLibraryVideos({ rootId }: { rootId: string }) {
  const [title, setTitle] = useState("");
  const [url, setUrl] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [result, refresh] = useQuery<{ libraryExternalVideos: LibraryExternalVideo[] }>({
    query: LIST, variables: { rootId }, requestPolicy: "network-only",
  });
  const [addState, add] = useMutation<{ addLibraryYoutubeVideo: { id: string } }>(ADD);
  const [removeState, remove] = useMutation<{ removeLibraryYoutubeVideo: boolean }>(REMOVE);
  const pending = addState.fetching || removeState.fetching;
  const videos = result.data?.libraryExternalVideos ?? [];

  return (
    <Panel title={t("YouTube videos")}>
      <p className="muted-copy">{t("Paste a link to use its title and channel from YouTube. Playback opens on YouTube.")}</p>
      <form className="stack" onSubmit={async (event) => {
        event.preventDefault();
        if (pending || !url.trim()) return;
        setProblem(null);
        const response = await add({ rootId, url: url.trim(), ...(title.trim() ? { title: title.trim() } : {}) });
        if (response.error || !response.data?.addLibraryYoutubeVideo) {
          setProblem(response.error?.message ?? t("Could not add the YouTube video."));
          return;
        }
        setTitle(""); setUrl("");
        refresh({ requestPolicy: "network-only" });
      }}>
        <fieldset className="dialog-fields" disabled={pending}>
          <label>{t("YouTube video URL")}<input required type="url" placeholder="https://www.youtube.com/watch?v=…" value={url} onChange={(event) => setUrl(event.target.value)} /></label>
          <label>{t("Video title (optional)")}<input maxLength={160} value={title} onChange={(event) => setTitle(event.target.value)} /></label>
        </fieldset>
        <button className="primary-button" type="submit" disabled={pending || !url.trim()}>{addState.fetching ? t("Adding video…") : t("Add YouTube video")}</button>
      </form>
      {(problem || result.error) && <p className="error-card" role="alert">{problem ?? result.error?.message}</p>}
      {!result.fetching && !result.error && videos.length === 0 && <p className="muted-copy">{t("No YouTube videos added yet.")}</p>}
      {videos.length > 0 && <ul className="saved-video-list" aria-label={t("Saved YouTube videos")}>
        {videos.map((video) => <li key={video.id}>
          <a className="saved-video-link" href={video.url} target="_blank" rel="noreferrer">
            <VideoThumbnail key={video.thumbnailUrl} url={video.thumbnailUrl} />
            <span>
              <strong>{video.title}</strong>
              {video.channel && <small>{video.channel}</small>}
            </span>
          </a>
          <button type="button" className="secondary-button" disabled={pending} aria-label={t("Remove {video}", { video: video.title })} onClick={async () => {
            setProblem(null);
            const response = await remove({ rootId, videoId: video.id });
            if (response.error || !response.data?.removeLibraryYoutubeVideo) {
              setProblem(response.error?.message ?? t("Could not remove the YouTube video."));
            }
            refresh({ requestPolicy: "network-only" });
          }}>{t("Remove")}</button>
        </li>)}
      </ul>}
    </Panel>
  );
}
