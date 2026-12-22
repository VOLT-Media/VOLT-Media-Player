/** Keep aligned with the server TV boundary. Screen size never identifies a TV. */
export function isTelevision(userAgent: string): boolean {
  return /smart[ -]?tv|hbbtv|appletv|googletv|android tv|web0s|netcast|viera|bravia|vidaa|hisense tv/i.test(userAgent)
    || /tizen/i.test(userAgent) && / tv/i.test(userAgent)
    || userAgent.split(/[^a-z0-9]/i).some(word => /^aft[a-z0-9]+$/i.test(word));
}

export function browserPlatform(userAgent: string): string {
  return /vidaa/i.test(userAgent) ? "vidaa" : isTelevision(userAgent) ? "television" : "web";
}

/** Vendor remote Back keys, kept separate from ordinary desktop shortcuts. */
export function isTelevisionBackKey(event: { key: string; keyCode: number }): boolean {
  return ["Escape", "GoBack", "BrowserBack"].includes(event.key) || [461, 10009].includes(event.keyCode);
}

/**
 * Tell the Android TV host that the web player consumed Back (closing a menu or
 * moving focus), so it neither exits nor traverses history. Older hosts ignore it.
 */
export function markTelevisionBackHandled(): void {
  if (typeof document !== "undefined") document.documentElement.dataset.voltBackHandled = "true";
}
