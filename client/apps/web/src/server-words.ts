import { msg, t } from "@volt/web-foundation";

/** Names the server gives its own shelves. It only sends them in English. */
const SHELVES: string[] = [
  msg("For You"), msg("Because You Watched"), msg("Rediscover"), msg("Hidden Gems"), msg("Based on Your Recent Watching"),
  msg("Familiar Favourites"), msg("Something Different"), msg("Recommended Movies"), msg("Recommended Shows"),
  msg("Recently Added"), msg("Trending Now"), msg("Top 10"), msg("Most Watched"), msg("Popular This Week"), msg("New Releases"),
  msg("Critically Acclaimed"), msg("Leaving Soon"), msg("Watch It Again"), msg("My List"), msg("Popular Movies"),
  msg("New Movies"), msg("Award Winners"), msg("90-Minute Movies"), msg("Epic Movies"), msg("Movie Night"),
  msg("Sequels & Franchises"), msg("Popular Shows"), msg("New Episodes"), msg("Binge-Worthy Series"), msg("Miniseries"),
  msg("Completed Series"), msg("One-Hour Dramas"), msg("Sitcoms"), msg("Popular Anime"), msg("Currently Watching Anime"),
  msg("New Anime"), msg("Anime Movies"), msg("Short Anime"), msg("Long-Running Series"), msg("Action Anime"),
  msg("Fantasy Anime"), msg("Picked for You"), msg("More Like This"), msg("All Titles"),
];

/** A shelf name from the server in the chosen language. Genre names and names VOLT doesn't know stay as sent. */
export function shelfName(label: string): string {
  if (SHELVES.includes(label)) return t(label);
  const watched = label.match(/^Because You Watched (.+)$/)?.[1];
  if (watched) return t("Because You Watched {title}", { title: watched });
  const liked = label.match(/^Because You Like (.+)$/)?.[1];
  return liked ? t("Because You Like {genre}", { genre: liked }) : label;
}

/** "Season 2" and "Episode 5", wherever the server put them, in the chosen language. */
export function episodeWords(text: string | null | undefined): string {
  if (!text) return "";
  if (text === "Specials") return t("Specials");
  return text.replace(/\bSeason (\d+)\b/g, (_, number: string) => t("Season {number}", { number }))
    .replace(/\bEpisode (\d+)\b/g, (_, number: string) => t("Episode {number}", { number }));
}
