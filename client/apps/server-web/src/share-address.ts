import { t } from "@volt/web-foundation";
/** Building links other people open: this page's own address is often `localhost`. */
const STORAGE_KEY = "volt.admin.share_address";

function onlyThisComputer(hostname: string): boolean {
  return hostname === "localhost" || hostname.endsWith(".localhost") || hostname === "[::1]" || hostname.startsWith("127.");
}

function parse(address: string): URL | null {
  const typed = address.trim();
  if (!typed) return null;
  try {
    const url = new URL(/^[a-z]+:\/\//i.test(typed) ? typed : `http://${typed}`);
    return /^https?:$/.test(url.protocol) && !url.username && !url.password ? url : null;
  } catch {
    return null;
  }
}

export function startingShareAddress(homeNetworkHost: string | null): string {
  if (!onlyThisComputer(window.location.hostname)) return window.location.origin;
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved && !shareAddressProblem(saved)) return saved;
  } catch { /* Storage is turned off. */ }
  const { protocol, port } = window.location;
  return homeNetworkHost ? `${protocol}//${homeNetworkHost}${port ? `:${port}` : ""}` : "";
}

export function rememberShareAddress(address: string): void {
  try { window.localStorage.setItem(STORAGE_KEY, address.trim()); } catch { /* Storage is turned off. */ }
}

export function shareAddressProblem(address: string): string | null {
  if (!address.trim()) return t("Enter the address other devices use to reach this server.");
  const url = parse(address);
  if (!url) return t("That isn’t a web address. It should look like http://192.168.1.10:7070.");
  if (onlyThisComputer(url.hostname)) return t("{hostname} only works on this computer. Enter the address other devices use.", { hostname: url.hostname });
  return null;
}

/** Just the server part of an address that `shareAddressProblem` accepts. */
export function shareAddressOrigin(address: string): string {
  return parse(address)!.origin;
}

/** The secret goes in the fragment, which browsers keep out of requests and server logs. */
export function accountLinkUrl(address: string, token: string): string {
  return `${shareAddressOrigin(address)}/player/join#${token}`;
}
