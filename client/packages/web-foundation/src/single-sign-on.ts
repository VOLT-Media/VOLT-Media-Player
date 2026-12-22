/** The other way to sign in, as the server describes it to people who are signed out. */
export type SingleSignOnProvider = { name: string; addresses: string[] };

/** Where the provider sends people back to. The server registers the same path. */
export const SINGLE_SIGN_ON_ROUTE = "/player/sso";

/** What a browser remembers while it is at the provider. */
export type SingleSignOnTrip = { name: string; returnTo: string; connecting: boolean };

const TRIP_KEY = "volt.browser.single_sign_on";

export function rememberSingleSignOnTrip(trip: SingleSignOnTrip): void {
  try { window.sessionStorage.setItem(TRIP_KEY, JSON.stringify(trip)); } catch { /* Storage is turned off. */ }
}

export function readSingleSignOnTrip(): SingleSignOnTrip | null {
  try {
    const trip = JSON.parse(window.sessionStorage.getItem(TRIP_KEY) ?? "null") as Partial<SingleSignOnTrip> | null;
    if (typeof trip?.name !== "string" || typeof trip.returnTo !== "string") return null;
    return { name: trip.name, returnTo: ownPage(trip.returnTo), connecting: trip.connecting === true };
  } catch {
    return null;
  }
}

export function forgetSingleSignOnTrip(): void {
  try { window.sessionStorage.removeItem(TRIP_KEY); } catch { /* Storage is turned off. */ }
}

function ownPage(path: string): string {
  return /^\/(?:player|admin)(?:[/?#]|$)/.test(path) ? path : "/player";
}

/** Volt's apps show these pages in a view that can't open other sites. */
export function insideVoltApp(): boolean {
  if (typeof window === "undefined") return false;
  return "VoltNativeVideo" in window || Boolean((window as { chrome?: { webview?: unknown } }).chrome?.webview);
}
