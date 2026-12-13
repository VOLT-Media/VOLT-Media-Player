import { useContext, useState } from "react";
import type { PlayerTitleCard } from "@volt/web-foundation";
import { ArtworkAccessToken, useArtworkUrl } from "./browse";
import "./subscriptions-row.css";

export type Subscription = { name: string; count: number; imageUrl: string | null };

/** One entry per channel, busiest first, with a video thumbnail to stand in for the channel picture. */
export function subscriptionsFrom(cards: PlayerTitleCard[], authorOf: (card: PlayerTitleCard) => string): Subscription[] {
  const channels = new Map<string, Subscription>();
  for (const card of cards) {
    const name = authorOf(card);
    if (!name) continue;
    const entry = channels.get(name) ?? { name, count: 0, imageUrl: null };
    entry.count += 1;
    entry.imageUrl ??= card.posterUrl ?? card.backdropUrl ?? null;
    channels.set(name, entry);
  }
  return [...channels.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
}

function initials(name: string) {
  const words = name.replace(/[^\p{L}\p{N}\s]/gu, " ").trim().split(/\s+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? "?").slice(0, 2)).toUpperCase();
}

function Avatar({ name, imageUrl }: { name: string; imageUrl: string | null }) {
  const [failed, setFailed] = useState(false);
  const src = useArtworkUrl(imageUrl, useContext(ArtworkAccessToken));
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
    <h2 id="subscriptions-title">Subscriptions</h2>
    <div className="subscriptions-row" role="group" aria-label="Channels">
      <button type="button" className="subscription" aria-pressed={!selected} onClick={() => onSelect("")}>
        <span className="subscription-avatar subscription-all" aria-hidden="true">All</span>
        <span className="subscription-name">All channels</span>
      </button>
      {subscriptions.map(channel => <button key={channel.name} type="button" className="subscription"
        aria-pressed={selected === channel.name} title={`${channel.name} · ${channel.count} ${channel.count === 1 ? "video" : "videos"}`}
        onClick={() => onSelect(selected === channel.name ? "" : channel.name)}>
        <Avatar name={channel.name} imageUrl={channel.imageUrl} />
        <span className="subscription-name">{channel.name}</span>
      </button>)}
    </div>
  </section>;
}
