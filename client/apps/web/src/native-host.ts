/**
 * Standard web media APIs, provided by the VOLT phone and Apple apps.
 *
 * Those apps play video in a native player beneath the page (see native-video.ts), so
 * the browser's own Media Session, fullscreen and picture in picture either do not exist
 * or act on an empty <video>. This module routes the standard APIs to the app while its
 * player is in use. Page code keeps using navigator.mediaSession, requestFullscreen() and
 * requestPictureInPicture() and needs no special cases.
 *
 * The Android TV app and ordinary browsers do not report these features and are untouched.
 */
export type NativeHostFeatures = {
  /** The app shows lock-screen controls for its own player. */
  mediaSession?: boolean;
  /** The app also shows them for audio the page plays itself, such as music. */
  pageMedia?: boolean;
  fullscreen?: boolean;
  pictureInPicture?: boolean;
  volume?: boolean;
  airPlay?: boolean;
};

type NativeHostBridge = {
  features?(): string;
  setMediaSession?(session: string): void;
  setFullscreen?(active: boolean): void;
  setPictureInPicture?(active: boolean): void;
  setVolume?(volume: number, muted: boolean): void;
  showAirPlayPicker?(): void;
};

export type NativeHostMessage =
  | { type: "action"; action: MediaSessionAction; seekTime?: number; seekOffset?: number }
  | { type: "fullscreen"; active: boolean }
  | { type: "pictureinpicture"; active: boolean }
  | { type: "airplay"; available: boolean; active: boolean };

declare global {
  interface Window {
    __voltNativeHost?: (message: NativeHostMessage) => void;
  }
}

const ARTWORK_SIZE = 512;

function hostBridge(): NativeHostBridge | null {
  return typeof window === "undefined" ? null : (window.VoltNativeVideo as NativeHostBridge | undefined) ?? null;
}

function hostFeatures(bridge: NativeHostBridge | null): NativeHostFeatures | null {
  try {
    const value = bridge?.features?.();
    return value ? JSON.parse(value) as NativeHostFeatures : null;
  } catch {
    return null;
  }
}

type AirPlayVideo = HTMLVideoElement & {
  webkitShowPlaybackTargetPicker?: () => void;
  webkitCurrentPlaybackTargetIsWireless?: boolean;
};

const nativePlayerActive = () => document.documentElement.dataset.nativeVideo === "active";
const nativeVideoElement = () => document.querySelector<HTMLVideoElement>("video[data-native-video]");

/** The WebView on Android has no MediaMetadata, and pages construct it before using a session. */
class HostMediaMetadata {
  title: string; artist: string; album: string; artwork: readonly MediaImage[];
  constructor(init: MediaMetadataInit = {}) {
    this.title = init.title ?? "";
    this.artist = init.artist ?? "";
    this.album = init.album ?? "";
    this.artwork = (init.artwork ?? []).map(image => ({ ...image, src: new URL(image.src, document.baseURI).href }));
  }
}

/** Artwork the app can show without signing in: a small JPEG, or the address if another site owns it. */
async function readArtwork(src: string): Promise<{ data: string } | { url: string }> {
  try {
    const response = await fetch(src, { credentials: "same-origin" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const image = await createImageBitmap(await response.blob());
    const scale = Math.min(1, ARTWORK_SIZE / Math.max(image.width, image.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.width * scale));
    canvas.height = Math.max(1, Math.round(image.height * scale));
    canvas.getContext("2d")!.drawImage(image, 0, 0, canvas.width, canvas.height);
    image.close();
    return { data: canvas.toDataURL("image/jpeg", 0.85).split(",")[1] };
  } catch {
    return { url: src };
  }
}

/** Prefer the smallest image that still fills a lock screen; unknown sizes count as large enough. */
export function chooseArtwork(images: readonly MediaImage[]): string | null {
  const sized = images.map(image => ({ src: image.src, size: Number.parseInt(image.sizes ?? "", 10) || ARTWORK_SIZE }));
  const enough = sized.filter(image => image.size >= ARTWORK_SIZE).sort((a, b) => a.size - b.size);
  return (enough[0] ?? sized.sort((a, b) => b.size - a.size)[0])?.src ?? null;
}

function installMediaSession(bridge: NativeHostBridge, features: NativeHostFeatures) {
  const original = navigator.mediaSession as MediaSession | undefined;
  const handlers = new Map<MediaSessionAction, MediaSessionActionHandler>();
  let metadata: MediaMetadata | null = null;
  let playbackState: MediaSessionPlaybackState = "none";
  let position: MediaPositionState | null = null;
  let artwork: { src: string; image: { data: string } | { url: string } } | null = null;
  let queued = false;

  /** WebKit publishes the page's own audio by itself; it must not compete with the native player. */
  const originalInUse = () => original && !features.pageMedia && !nativePlayerActive();

  const forward = () => {
    queued = false;
    if (!features.pageMedia && !nativePlayerActive()) return;
    const src = metadata ? chooseArtwork(metadata.artwork) : null;
    bridge.setMediaSession?.(JSON.stringify({
      source: nativePlayerActive() ? "player" : "page",
      metadata: metadata && {
        title: metadata.title, artist: metadata.artist, album: metadata.album,
        artwork: src && artwork?.src === src ? artwork.image : null,
      },
      actions: [...handlers.keys()],
      playbackState,
      position: position && {
        duration: Number.isFinite(position.duration) ? position.duration : null,
        position: position.position ?? 0,
        playbackRate: position.playbackRate ?? 1,
      },
    }));
    if (src && artwork?.src !== src) {
      void readArtwork(src).then(image => {
        if (!metadata || chooseArtwork(metadata.artwork) !== src) return;
        artwork = { src, image };
        changed();
      });
    }
  };
  const changed = () => {
    if (queued) return;
    queued = true;
    queueMicrotask(forward);
  };
  const setOriginalHandler = (action: MediaSessionAction, handler: MediaSessionActionHandler | null) => {
    try { original?.setActionHandler(action, handler); } catch { /* This engine lacks the action. */ }
  };

  const session = {
    get metadata() { return metadata; },
    set metadata(value: MediaMetadata | null) {
      metadata = value;
      if (originalInUse()) original!.metadata = value;
      changed();
    },
    get playbackState() { return playbackState; },
    set playbackState(value: MediaSessionPlaybackState) {
      playbackState = value;
      if (originalInUse()) original!.playbackState = value;
      changed();
    },
    setActionHandler(action: MediaSessionAction, handler: MediaSessionActionHandler | null) {
      if (handler) handlers.set(action, handler);
      else handlers.delete(action);
      if (originalInUse()) setOriginalHandler(action, handler);
      changed();
    },
    setPositionState(state?: MediaPositionState) {
      position = state ?? null;
      if (originalInUse()) original!.setPositionState(state);
      changed();
    },
  };
  Object.defineProperty(navigator, "mediaSession", { configurable: true, value: session });
  if (typeof window.MediaMetadata === "undefined") {
    Object.defineProperty(window, "MediaMetadata", { configurable: true, writable: true, value: HostMediaMetadata });
  }

  return {
    act(details: MediaSessionActionDetails) { handlers.get(details.action)?.(details); },
    refresh: changed,
    /** Hand the session over when the native player starts or stops. */
    playerChanged() {
      if (original && !features.pageMedia) {
        const use = originalInUse();
        original.metadata = use ? metadata : null;
        original.playbackState = use ? playbackState : "none";
        for (const [action, handler] of handlers) setOriginalHandler(action, use ? handler : null);
      }
      // What is left describes the title that just closed, not something the page plays.
      if (nativePlayerActive()) changed();
    },
  };
}

function installFullscreen(bridge: NativeHostBridge) {
  const requestFullscreen = Element.prototype.requestFullscreen as Element["requestFullscreen"] | undefined;
  const exitFullscreen = document.exitFullscreen?.bind(document) as (() => Promise<void>) | undefined;
  const inherited = Object.getOwnPropertyDescriptor(Document.prototype, "fullscreenElement");
  const enabled = Object.getOwnPropertyDescriptor(Document.prototype, "fullscreenEnabled");
  let element: Element | null = null;

  const changed = (active: boolean) => {
    if (active === (element !== null)) return;
    const target: Element | null = active ? document.querySelector(".watch-stage") ?? document.documentElement : element;
    element = active ? target : null;
    (target?.isConnected ? target : document).dispatchEvent(new Event("fullscreenchange", { bubbles: true }));
  };
  Object.defineProperty(document, "fullscreenElement", {
    configurable: true, get: () => element ?? inherited?.get?.call(document) ?? null,
  });
  Object.defineProperty(document, "fullscreenEnabled", {
    configurable: true, get: () => nativePlayerActive() || Boolean(enabled?.get?.call(document)),
  });
  Element.prototype.requestFullscreen = function (this: Element, options?: FullscreenOptions) {
    if (!nativePlayerActive()) {
      return requestFullscreen ? requestFullscreen.call(this, options) : Promise.reject(new TypeError("Fullscreen is not available."));
    }
    bridge.setFullscreen?.(true);
    if (element === null) {
      element = this;
      this.dispatchEvent(new Event("fullscreenchange", { bubbles: true }));
    }
    return Promise.resolve();
  };
  document.exitFullscreen = () => {
    if (element === null) return exitFullscreen?.() ?? Promise.resolve();
    bridge.setFullscreen?.(false);
    changed(false);
    return Promise.resolve();
  };
  // Fullscreen outlasts one title, so the next episode keeps it, and ends with the watch screen.
  const observer = new MutationObserver(() => {
    if (element !== null && !element.isConnected) void document.exitFullscreen();
  });
  observer.observe(document.body, { childList: true, subtree: true });
  return { changed, disconnect: () => observer.disconnect() };
}

function installPictureInPicture(bridge: NativeHostBridge) {
  const request = HTMLVideoElement.prototype.requestPictureInPicture as HTMLVideoElement["requestPictureInPicture"] | undefined;
  const exit = document.exitPictureInPicture?.bind(document) as (() => Promise<void>) | undefined;
  const inherited = Object.getOwnPropertyDescriptor(Document.prototype, "pictureInPictureElement");
  let element: HTMLVideoElement | null = null;

  Object.defineProperty(document, "pictureInPictureEnabled", { configurable: true, get: () => true });
  Object.defineProperty(document, "pictureInPictureElement", {
    configurable: true, get: () => element ?? inherited?.get?.call(document) ?? null,
  });
  HTMLVideoElement.prototype.requestPictureInPicture = function (this: HTMLVideoElement) {
    if (!this.dataset.nativeVideo || !nativePlayerActive()) {
      return request ? request.call(this) : Promise.reject(new DOMException("Picture in picture is not available.", "NotSupportedError"));
    }
    bridge.setPictureInPicture?.(true);
    // The app owns the window, so there is no PictureInPictureWindow to hand back.
    return Promise.resolve({ width: 0, height: 0 } as PictureInPictureWindow);
  };
  document.exitPictureInPicture = () => {
    if (element === null) return exit?.() ?? Promise.resolve();
    bridge.setPictureInPicture?.(false);
    return Promise.resolve();
  };
  return {
    changed(active: boolean) {
      if (active === (element !== null)) return;
      const video = active ? nativeVideoElement() : element;
      element = active ? video : null;
      video?.dispatchEvent(new Event(active ? "enterpictureinpicture" : "leavepictureinpicture", { bubbles: true }));
    },
  };
}

/** Safari's AirPlay API, which would otherwise act on the empty <video>. */
function installAirPlay(bridge: NativeHostBridge) {
  const prototype = HTMLVideoElement.prototype as AirPlayVideo;
  const show = prototype.webkitShowPlaybackTargetPicker;
  const inherited = findDescriptor(prototype, "webkitCurrentPlaybackTargetIsWireless");
  let active = false;

  Object.defineProperty(prototype, "webkitShowPlaybackTargetPicker", {
    configurable: true, writable: true,
    value: function (this: AirPlayVideo) {
      if (this.dataset.nativeVideo) bridge.showAirPlayPicker?.();
      else show?.call(this);
    },
  });
  Object.defineProperty(prototype, "webkitCurrentPlaybackTargetIsWireless", {
    configurable: true,
    get(this: AirPlayVideo) { return this.dataset.nativeVideo ? active : inherited?.get?.call(this) ?? false; },
  });
  return {
    changed(available: boolean, nowActive: boolean) {
      const video = nativeVideoElement();
      video?.dispatchEvent(Object.assign(new Event("webkitplaybacktargetavailabilitychanged"),
        { availability: available ? "available" : "not-available" }));
      if (active === nowActive) return;
      active = nowActive;
      video?.dispatchEvent(new Event("webkitcurrentplaybacktargetiswirelesschanged"));
    },
    playerStopped() { active = false; },
  };
}

function findDescriptor(object: object | null, name: string): PropertyDescriptor | undefined {
  for (let owner = object; owner; owner = Object.getPrototypeOf(owner)) {
    const found = Object.getOwnPropertyDescriptor(owner, name);
    if (found) return found;
  }
  return undefined;
}

/** Returns a function that undoes the event wiring; only tests need it. */
export function installNativeHost(): () => void {
  const bridge = hostBridge();
  const features = hostFeatures(bridge);
  if (!bridge || !features) return () => {};

  const session = features.mediaSession ? installMediaSession(bridge, features) : null;
  const fullscreen = features.fullscreen ? installFullscreen(bridge) : null;
  const pictureInPicture = features.pictureInPicture ? installPictureInPicture(bridge) : null;
  // The page's own window would show the empty <video>.
  if (!pictureInPicture) Object.defineProperty(document, "pictureInPictureEnabled", { configurable: true, get: () => false });

  const airPlay = features.airPlay ? installAirPlay(bridge) : null;

  window.__voltNativeHost = message => {
    if (message.type === "action") {
      session?.act({ action: message.action, seekTime: message.seekTime, seekOffset: message.seekOffset });
    } else if (message.type === "fullscreen") fullscreen?.changed(message.active);
    else if (message.type === "pictureinpicture") pictureInPicture?.changed(message.active);
    else if (message.type === "airplay") airPlay?.changed(message.available, message.active);
  };

  // Volume is set on the page's element, which makes no sound while the app plays.
  const volumeChanged = (event: Event) => {
    const video = event.target;
    if (video instanceof HTMLVideoElement && video.dataset.nativeVideo) bridge.setVolume?.(video.volume, video.muted);
  };
  if (features.volume) document.addEventListener("volumechange", volumeChanged, true);

  // A new source starts without a description in the app, even when the title stays the same.
  const sourceChanged = (event: Event) => {
    if (event.target instanceof HTMLVideoElement && event.target.dataset.nativeVideo) session?.refresh();
  };
  document.addEventListener("loadstart", sourceChanged, true);

  let active = nativePlayerActive();
  const observer = new MutationObserver(() => {
    if (active === nativePlayerActive()) return;
    active = nativePlayerActive();
    if (active) {
      const video = nativeVideoElement();
      if (features.volume && video) bridge.setVolume?.(video.volume, video.muted);
    } else {
      pictureInPicture?.changed(false);
      airPlay?.playerStopped();
    }
    session?.playerChanged();
  });
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-native-video"] });

  return () => {
    observer.disconnect();
    fullscreen?.disconnect();
    document.removeEventListener("loadstart", sourceChanged, true);
    document.removeEventListener("volumechange", volumeChanged, true);
    delete window.__voltNativeHost;
  };
}
