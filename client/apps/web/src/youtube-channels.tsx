import { useEffect, useMemo, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { playerWatchRoute, type PlayerLibrary, type PlayerTitleCard, t, plural } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseArtwork } from "./browse";
import { ExpandableTitles } from "./title-preview";
import { televisionWatchState } from "./tv-browse-playback";

export type YouTubeChannel = { name: string; videos: PlayerTitleCard[]; library: PlayerLibrary };

type SearchPage = { playerSearch: { libraries: { library: PlayerLibrary; items: PlayerTitleCard[]; totalCount: number }[] } };
const PAGE = 200;

/** Every downloaded YouTube video, grouped by its channel (the card subtitle). */
async function loadChannels(runtime: VoltRuntimeLike, libraries: PlayerLibrary[]): Promise<YouTubeChannel[]> {
  const channels = new Map<string, YouTubeChannel>();
  for (const library of libraries.filter(item => item.collectionType === "youtube")) {
    // Search matches the library's name on every title, and its cards carry the channel.
    for (let offset = 0; offset < 10_000; offset += PAGE) {
      const data = await runtime.loadPlayerSearch(library.name, { limit: PAGE, offset }) as SearchPage;
      const group = data.playerSearch.libraries.find(entry => entry.library.id === library.id);
      for (const video of group?.items ?? []) {
        const name = video.subtitle?.trim();
        if (!name || /^\d{4}$/.test(name)) continue;
        const key = name.toLocaleLowerCase();
        const channel = channels.get(key) ?? { name, videos: [], library };
        channel.videos.push(video);
        channels.set(key, channel);
      }
      if (!group || offset + PAGE >= group.totalCount) break;
    }
  }
  return [...channels.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

export function useYouTubeChannels(runtime: VoltRuntimeLike, libraries: PlayerLibrary[], enabled: boolean, revision = 0) {
  const [channels, setChannels] = useState<YouTubeChannel[] | null>(null);
  const key = libraries.filter(item => item.collectionType === "youtube").map(item => `${item.id}:${item.name}`).join("|");
  useEffect(() => {
    if (!enabled || !key) return;
    let active = true;
    void loadChannels(runtime, libraries).then(value => { if (active) setChannels(value); })
      .catch(() => { if (active) setChannels([]); });
    return () => { active = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [runtime, key, enabled, revision]);
  return channels;
}

const videoCount = (n: number) => plural(n, "{count} video", "{count} videos");

export const channelRoute = (name: string) => `/player/discover?channel=${encodeURIComponent(name)}`;

/** Search page cards that open one YouTube channel's videos. */
export function YouTubeChannelCards({ channels }: { channels: YouTubeChannel[] }) {
  if (!channels.length) return null;
  return <section className="channel-cards" aria-labelledby="channel-cards-title">
    <h2 id="channel-cards-title">{t("YouTube channels")}</h2>
    <div className="channel-grid">
      {channels.map(channel => {
        const art = channel.videos.find(video => video.backdropUrl || video.posterUrl);
        return <Link key={channel.name} to={channelRoute(channel.name)} className="channel-card"
          aria-label={`${channel.name}, ${videoCount(channel.videos.length)}`}>
          <BrowseArtwork url={art?.backdropUrl ?? art?.posterUrl} title={channel.name} />
          <span><strong>{channel.name}</strong><small>{videoCount(channel.videos.length)}</small></span>
        </Link>;
      })}
    </div>
  </section>;
}

/** One channel's videos as the six-wide video grid. */
export function YouTubeChannelVideos({ channel, runtime }: { channel: YouTubeChannel; runtime: VoltRuntimeLike }) {
  const navigate = useNavigate();
  const videos = useMemo(() => [...channel.videos].sort((a, b) => a.title.localeCompare(b.title)), [channel]);
  return <section className="channel-videos" aria-label={t("{channel} videos", { channel: channel.name })}>
    <p className="channel-count">{videoCount(videos.length)} · {channel.library.name}</p>
    <ExpandableTitles grid video items={videos} librarySlug={channel.library.slug} title={channel.name} runtime={runtime}
      onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: televisionWatchState(resume) })} />
  </section>;
}
