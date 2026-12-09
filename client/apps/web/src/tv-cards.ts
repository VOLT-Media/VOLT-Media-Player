/** How cards tell the TV remote layer what OK should play. */
export type TelevisionPlayTarget = { playableRef: string; resume: boolean };

/** OK on a title card plays it: resume first, then the next episode, then the title itself. */
export function televisionPlayTarget(title: {
  playableRef?: string | null;
  resumeEntry?: { playableRef: string; resumable?: boolean } | null;
  nextUpEntry?: { playableRef: string } | null;
}): TelevisionPlayTarget | null {
  if (title.resumeEntry?.playableRef) return { playableRef: title.resumeEntry.playableRef, resume: title.resumeEntry.resumable !== false };
  if (title.nextUpEntry?.playableRef) return { playableRef: title.nextUpEntry.playableRef, resume: false };
  return title.playableRef ? { playableRef: title.playableRef, resume: true } : null;
}

/** Attributes a card sets so the remote's OK plays it and a long press shows details. */
export function televisionPlayAttributes(target: TelevisionPlayTarget | null | "deferred") {
  if (!target) return {};
  if (target === "deferred") return { "data-tv-play": "deferred" };
  return { "data-tv-play": target.playableRef, "data-tv-resume": target.resume ? "true" : "false" };
}

export const TELEVISION_PLAY_EVENT = "volt:tv-play";

