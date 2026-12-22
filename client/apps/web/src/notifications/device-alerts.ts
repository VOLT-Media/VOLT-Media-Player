/**
 * Alerts on this device while the player is closed: through the VOLT app where it
 * offers them, otherwise through the browser's own push service.
 */
import { registerApp, registerBrowser, removeApp, removeBrowser, type Inbox } from "./api";

/** Provided by the VOLT phone and Apple apps. */
type AlertsBridge = {
  /** "on", "off", or "blocked" when the device's settings forbid notifications. */
  state(): string;
  /** Asks for permission, then checks this server from time to time. */
  enable(server: string, key: string): void;
  disable(): void;
};

declare global {
  interface Window {
    VoltAlerts?: AlertsBridge;
    /** The app calls this after `enable` with its new state. */
    __voltAlertsChanged?: (state: string) => void;
    /** The app calls this when an alert is pressed while the player is open. */
    __voltOpenAlert?: (path: string) => void;
  }
}

export type DeviceAlerts =
  | { kind: "app" | "browser"; state: "on" | "off" | "blocked" }
  | { kind: "unavailable"; reason: "insecure" | "unsupported" };

const WORKER = "/player/notifications-worker.js";
const REGISTERED = "volt.notifications.address";
/** Long enough to read the question the device asks. */
const PERMISSION_TIMEOUT_MS = 120_000;

const appState = (state: string | undefined) => state === "on" || state === "blocked" ? state : "off";

async function browserSubscription(): Promise<PushSubscription | null> {
  const worker = await navigator.serviceWorker.getRegistration("/player/");
  return await worker?.pushManager?.getSubscription() ?? null;
}

const pushSupported = () => "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;

export async function readDeviceAlerts(inbox: Inbox): Promise<DeviceAlerts> {
  if (window.VoltAlerts) {
    const state = appState(window.VoltAlerts.state());
    return { kind: "app", state: state === "on" && !inbox.appRegistered ? "off" : state };
  }
  if (!pushSupported()) return { kind: "unavailable", reason: window.isSecureContext === false ? "insecure" : "unsupported" };
  if (Notification.permission === "denied") return { kind: "browser", state: "blocked" };
  return { kind: "browser", state: inbox.browserRegistered && await browserSubscription() ? "on" : "off" };
}

function decodeKey(key: string): Uint8Array<ArrayBuffer> {
  const text = atob(key.replaceAll("-", "+").replaceAll("_", "/"));
  return Uint8Array.from(text, character => character.charCodeAt(0));
}

function sameKey(subscription: PushSubscription, key: Uint8Array) {
  const current = subscription.options?.applicationServerKey;
  if (!current) return true;
  const bytes = new Uint8Array(current);
  return bytes.length === key.length && bytes.every((byte, index) => byte === key[index]);
}

function rememberAddress(address: string | null) {
  try {
    if (address) localStorage.setItem(REGISTERED, address); else localStorage.removeItem(REGISTERED);
  } catch { /* It is registered again next time. */ }
}

async function subscribeBrowser(token: string, publicKey: string) {
  const worker = await navigator.serviceWorker.register(WORKER, { scope: "/player/" });
  await navigator.serviceWorker.ready;
  const key = decodeKey(publicKey);
  let subscription = await worker.pushManager.getSubscription();
  // A subscription made for another key, such as before a restore, never works again.
  if (subscription && !sameKey(subscription, key)) { await subscription.unsubscribe(); subscription = null; }
  subscription ??= await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  await registerBrowser(token, subscription.toJSON());
  rememberAddress(subscription.endpoint);
}

async function enableApp(token: string) {
  const bridge = window.VoltAlerts!;
  const key = await registerApp(token);
  const state = await new Promise<string>(resolve => {
    const timer = setTimeout(() => resolve(bridge.state()), PERMISSION_TIMEOUT_MS);
    window.__voltAlertsChanged = value => { clearTimeout(timer); resolve(value); };
    bridge.enable(location.origin, key);
  });
  if (appState(state) !== "on") await removeApp(token);
}

export async function turnOnDeviceAlerts(token: string, inbox: Inbox) {
  if (window.VoltAlerts) return enableApp(token);
  if (await Notification.requestPermission() === "granted") await subscribeBrowser(token, inbox.pushPublicKey);
}

export async function turnOffDeviceAlerts(token: string) {
  if (window.VoltAlerts) {
    window.VoltAlerts.disable();
    await removeApp(token);
    return;
  }
  const subscription = await browserSubscription();
  rememberAddress(null);
  await removeBrowser(token);
  await subscription?.unsubscribe();
}

/**
 * Keeps alerts that are on for this device working after someone else signs in here,
 * the browser changes its push address, or the server gets a new key.
 */
export async function renewDeviceAlerts(token: string, inbox: Inbox) {
  if (window.VoltAlerts) {
    if (window.VoltAlerts.state() === "on" && !inbox.appRegistered) await enableApp(token);
    return;
  }
  if (!pushSupported() || Notification.permission !== "granted") return;
  const subscription = await browserSubscription();
  if (!subscription) return;
  let remembered: string | null = null;
  try { remembered = localStorage.getItem(REGISTERED); } catch { /* Register again. */ }
  if (!inbox.browserRegistered || remembered !== subscription.endpoint || !sameKey(subscription, decodeKey(inbox.pushPublicKey)))
    await subscribeBrowser(token, inbox.pushPublicKey);
}
