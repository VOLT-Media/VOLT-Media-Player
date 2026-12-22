import { t, plural } from "@volt/web-foundation";
import { useContext, useEffect, useState } from "react";
import type { PlayerTitleCard } from "@volt/web-foundation";
import { ArtworkAccessToken, useArtworkUrl } from "./browse";
import "./subscriptions-row.css";

export type Subscription = { name: string; count: number; imageUrl: string | null; channelImageUrl: string | null };

type VideoCard = Partial<Pick<PlayerTitleCard, "subtitle" | "posterUrl" | "backdropUrl">>;

/** The server finds the channel's own picture from one of its downloaded videos. */
export function channelImageUrl(card: VideoCard) {
  const id = (card.posterUrl ?? card.backdropUrl ?? "").match(/^\/artwork\/local\/source\/([^/?#]+)/)?.[1];
  return id ? `/artwork/channel/${id}` : null;
}

/** One entry per channel, busiest first, with a video thumbnail in case the channel picture is missing. */
export function subscriptionsFrom(cards: VideoCard[], authorOf: (card: VideoCard) => string): Subscription[] {
  const channels = new Map<string, Subscription>();
  for (const card of cards) {
    const name = authorOf(card);
    if (!name) continue;
    const entry = channels.get(name) ?? { name, count: 0, imageUrl: null, channelImageUrl: null };
    entry.count += 1;
    entry.imageUrl ??= card.posterUrl ?? card.backdropUrl ?? null;
    entry.channelImageUrl ??= channelImageUrl(card);
    channels.set(name, entry);
  }
  return [...channels.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
}

function initials(name: string) {
  const words = name.replace(/[^\p{L}\p{N}\s]/gu, " ").trim().split(/\s+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? "?").slice(0, 2)).toUpperCase();
}

/** Loads the channel picture with the viewer's token; null once the server has none. */
function useChannelImage(url: string | null, token: string | null) {
  const [image, setImage] = useState<{ url: string; src: string | null } | null>(null);
  useEffect(() => {
    if (!url || !token) return;
    const controller = new AbortController();
    let objectUrl: string | undefined;
    void (async () => {
      let src: string | null = null;
      try {
        const response = await fetch(url, { headers: { authorization: `Bearer ${token}` }, redirect: "error", signal: controller.signal });
        if (response.ok) src = objectUrl = URL.createObjectURL(await response.blob());
      } catch {
        // Fall back to a video thumbnail.
      }
      if (!controller.signal.aborted) setImage({ url, src });
    })();
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [url, token]);
  if (!url || !token) return null;
  return image?.url === url ? image.src : undefined;
}

function Avatar({ name, imageUrl, channelUrl }: { name: string; imageUrl: string | null; channelUrl: string | null }) {
  const [failed, setFailed] = useState(false);
  const token = useContext(ArtworkAccessToken);
  const channelSrc = useChannelImage(channelUrl, token);
  const thumbnail = useArtworkUrl(channelSrc === null ? imageUrl : null, token);
  // undefined while the channel picture is still loading, so the thumbnail doesn't flash first.
  const src = channelSrc === undefined ? undefined : channelSrc ?? thumbnail;
  let hash = 0;
  for (const char of name) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return <span className="subscription-avatar" style={{ backgroundColor: `hsl(${hash % 360} 38% 30%)` }} aria-hidden="true">
    {src && !failed ? <img src={src} alt="" loading="lazy" decoding="async" onError={() => setFailed(true)} /> : initials(name)}
  </span>;
}

/** Round channel pictures in a horizontal row; choosing one shows only that channel. */
export function SubscriptionsRow({ subscriptions, selected, onSelect }: {
  subscriptions: Subscription[]; selected: string; onSelect: (name: string) => void;
}) {
  if (subscriptions.length < 2) return null;
  return <section className="subscriptions" aria-labelledby="subscriptions-title">
    <h2 id="subscriptions-title">{t("Subscriptions")}</h2>
    <div className="subscriptions-row" role="group" aria-label={t("Channels")}>
      <button type="button" className="subscription" aria-pressed={!selected} onClick={() => onSelect("")}>
        <span className="subscription-avatar subscription-all" aria-hidden="true">{t("All")}</span>
        <span className="subscription-name">{t("All channels")}</span>
      </button>
      {subscriptions.map(channel => <button key={channel.name} type="button" className="subscription"
        aria-pressed={selected === channel.name} title={`${channel.name} · ${plural(channel.count, "{count} video", "{count} videos")}`}
        onClick={() => onSelect(selected === channel.name ? "" : channel.name)}>
        <Avatar name={channel.name} imageUrl={channel.imageUrl} channelUrl={channel.channelImageUrl} />
        <span className="subscription-name">{channel.name}</span>
      </button>)}
    </div>
  </section>;
}
