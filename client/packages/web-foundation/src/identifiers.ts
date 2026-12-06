/** UUIDs also work on LAN HTTP, where randomUUID is unavailable on iOS. */
export function browserUuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

const DEVICE_KEY = "volt.browser.client_device_id";
let transientDeviceId: string | null = null;

/** One install ID for both browser shells, even when storage is unavailable. */
export function browserDeviceId(renew = false): string {
  try {
    if (!renew) {
      const existing = window.localStorage.getItem(DEVICE_KEY);
      if (existing) return transientDeviceId = existing;
    }
  } catch { /* Private browsing may prohibit storage. */ }
  if (renew || !transientDeviceId) transientDeviceId = `volt-web-${browserUuid().replace(/-/g, "")}`;
  try { window.localStorage.setItem(DEVICE_KEY, transientDeviceId); } catch { /* Keep it for this session. */ }
  return transientDeviceId;
}
