import type { ComponentPropsWithoutRef, RefObject } from "react";
import { useEffect, useEffectEvent, useRef } from "react";
import Hls from "hls.js";
import { withStartupPlaylistRetries } from "./hls-startup";
import { waitForNativePlaylist } from "./native-playback";

import type { PlaybackControllerSnapshot, VoltRuntimeLike } from "./runtime/module";

const RETRYABLE_HLS_ERROR_DETAILS = new Set([
  "manifestLoadError",
  "manifestLoadTimeout",
  "levelLoadError",
  "levelLoadTimeout",
  "fragLoadError",
  "fragLoadTimeout",
  "audioTrackLoadError",
  "audioTrackLoadTimeout",
]);
const MAX_HLS_RECOVERY_ATTEMPTS = 8;

function resolvePlaybackUrl(url: string): string {
  if (typeof window === "undefined") {
    return url;
  }
  try {
    return new URL(url, window.location.href).href;
  } catch {
    return url;
  }
}

type WatchVideoBindings = Pick<
  ComponentPropsWithoutRef<"video">,
  | "onError"
  | "onEnded"
  | "onLoadedMetadata"
  | "onPause"
  | "onPlay"
  | "onPlaying"
  | "onProgress"
  | "onTimeUpdate"
>;

export function useWatchMediaBridge({
  controller,
  runtime,
  onPlaybackActivity,
}: {
  controller: PlaybackControllerSnapshot;
  runtime: VoltRuntimeLike;
  onPlaybackActivity: () => void;
}): {
  requestPlaybackStart: () => Promise<void>;
  videoBindings: WatchVideoBindings;
  videoRef: RefObject<HTMLVideoElement | null>;
} {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const hlsRef = useRef<Hls | null>(null);
  const sourceReadyRef = useRef(false);
  const sourceVersionRef = useRef(0);
  const hlsRetryTimerRef = useRef<number | null>(null);
  const activePlaybackGenerationRef = useRef(controller.playbackGeneration);
  const activeMediaMountVersionRef = useRef(controller.mediaMountVersion);
  const lastMediaRecoveryAttemptRef = useRef<number | null>(null);
  const lastAudioCodecSwapAttemptRef = useRef<number | null>(null);
  const playback = controller.playback;

  useEffect(() => {
    activePlaybackGenerationRef.current = controller.playbackGeneration;
    activeMediaMountVersionRef.current = controller.mediaMountVersion;
  }, [controller.mediaMountVersion, controller.playbackGeneration]);

  const bridgeEventIsCurrent = useEffectEvent(
    (playbackGeneration: number, mediaMountVersion: number) =>
      activePlaybackGenerationRef.current === playbackGeneration &&
      activeMediaMountVersionRef.current === mediaMountVersion,
  );

  const requestPlaybackStart = useEffectEvent(async () => {
    const video = videoRef.current;
    if (!video || !sourceReadyRef.current) {
      return;
    }
    const version = sourceVersionRef.current;
    try {
      await video.play();
    } catch (error) {
      if (version !== sourceVersionRef.current) return;
      const message = String(error);
      const errorName =
        typeof error === "object" &&
        error !== null &&
        "name" in error &&
        typeof (error as { name?: unknown }).name === "string"
          ? (error as { name: string }).name
          : "";
      if (message.includes("NotAllowedError") || errorName === "NotAllowedError") {
        runtime.bridgePlaybackActionRequired("Browser blocked automatic playback.");
        return;
      }
      if (
        errorName === "AbortError" ||
        message.includes("AbortError") ||
        message.includes("interrupted") ||
        message.includes("The play() request was interrupted")
      ) {
        runtime.bridgePlaybackRecovering("Starting stream…");
        return;
      }
      runtime.bridgePlaybackFatalError(message);
    }
  });

  useEffect(() => {
    const video = videoRef.current;
    if (!video) {
      return;
    }
    video.playbackRate = controller.playbackRate;
  }, [controller.playbackRate]);

  const startAttachedPlayback = useEffectEvent(() => {
    if (!controller.paused) void requestPlaybackStart();
  });

  useEffect(() => {
    const video = videoRef.current;
    if (!video) {
      return;
    }
    sourceReadyRef.current = false;
    const sourceVersion = ++sourceVersionRef.current;
    const playbackGeneration = controller.playbackGeneration;
    const mediaMountVersion = controller.mediaMountVersion;
    const bridgeCurrent = () => sourceVersionRef.current === sourceVersion && bridgeEventIsCurrent(playbackGeneration, mediaMountVersion);
    const prepareAbort = new AbortController();
    const invalidateSource = () => {
      delete video.dataset.playbackLease;
      prepareAbort.abort();
      sourceReadyRef.current = false;
      sourceVersionRef.current++;
    };
    const destroyHls = () => {
      hlsRef.current?.destroy();
      hlsRef.current = null;
    };
    const clearRetryTimer = () => {
      if (hlsRetryTimerRef.current !== null) {
        window.clearTimeout(hlsRetryTimerRef.current);
        hlsRetryTimerRef.current = null;
      }
    };

    destroyHls();
    clearRetryTimer();
    lastMediaRecoveryAttemptRef.current = null;
    lastAudioCodecSwapAttemptRef.current = null;

    if (!playback) {
      video.pause();
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom does not implement media loading.
      }
      return () => {
        invalidateSource();
        destroyHls();
        clearRetryTimer();
      };
    }

    if (controller.attachStrategy === "direct_file") {
      video.pause();
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom does not implement media loading.
      }
      if (!playback.delivery.fileUrl) {
        if (bridgeCurrent()) {
          runtime.bridgePlaybackFatalError("Direct-file playback URL is missing.");
        }
      } else {
        video.src = resolvePlaybackUrl(playback.delivery.fileUrl);
        sourceReadyRef.current = true;
      }
      return () => {
        invalidateSource();
        destroyHls();
        clearRetryTimer();
      };
    }

    const manifestUrl = playback.delivery.masterManifestUrl
      ? resolvePlaybackUrl(playback.delivery.masterManifestUrl)
      : null;
    if (!manifestUrl) {
      if (bridgeCurrent()) {
        runtime.bridgePlaybackFatalError("HLS manifest URL is missing.");
      }
      return () => {
        invalidateSource();
        destroyHls();
        clearRetryTimer();
      };
    }

    if (controller.attachStrategy === "native_hls") {
      video.pause();
      video.removeAttribute("src");
      video.load();
      const playlistUrl = playback.delivery.variantManifestUrl
        ? resolvePlaybackUrl(playback.delivery.variantManifestUrl) : manifestUrl;
      runtime.bridgePlaybackRecovering("Preparing stream…");
      void waitForNativePlaylist(playlistUrl, prepareAbort.signal).then(() => {
        if (!bridgeCurrent() || prepareAbort.signal.aborted) return;
        video.src = manifestUrl;
        video.load();
        sourceReadyRef.current = true;
        runtime.bridgeManifestParsed();
        startAttachedPlayback();
      }).catch(error => {
        if (!prepareAbort.signal.aborted && bridgeCurrent()) {
          runtime.bridgePlaybackFatalError(error instanceof Error ? error.message : String(error));
        }
      });
      return () => {
        invalidateSource();
        destroyHls();
        clearRetryTimer();
      };
    }

    let cancelled = false;
    const attachHls = (attempt = 0) => {
      if (cancelled) {
        return;
      }
      destroyHls();
      let starting = playback.session.selectedMethod === "HLS_TRANSCODE";
      const isStarting = () => starting;
      const hls = new Hls({
        startPosition: (controller.pendingClientOffsetMs ?? 0) / 1000,
        ...(starting ? {
          manifestLoadPolicy: withStartupPlaylistRetries(Hls.DefaultConfig.manifestLoadPolicy, isStarting),
          playlistLoadPolicy: withStartupPlaylistRetries(Hls.DefaultConfig.playlistLoadPolicy, isStarting),
        } : {}),
      });
      hls.on(Hls.Events.FRAG_BUFFERED, (_event, { frag }) => {
        if (frag.type === "main" && frag.sn !== "initSegment") starting = false;
      });
      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        if (cancelled || !bridgeCurrent()) {
          return;
        }
        clearRetryTimer();
        sourceReadyRef.current = true;
        runtime.bridgeManifestParsed();
        startAttachedPlayback();
      });
      hls.on(Hls.Events.ERROR, (_event, data) => {
        if (cancelled || !bridgeCurrent()) {
          return;
        }
        if (!data.fatal) {
          console.warn("Volt HLS warning", data);
          return;
        }
        runtime.bridgeHlsFatalError(
          data.type,
          data.details || "HLS playback failed.",
          data.response?.code ?? null,
        );
        if (data.type === Hls.ErrorTypes.MEDIA_ERROR) {
          const now = Date.now();
          if (
            lastMediaRecoveryAttemptRef.current === null ||
            now - lastMediaRecoveryAttemptRef.current > 3_000
          ) {
            lastMediaRecoveryAttemptRef.current = now;
            hls.recoverMediaError();
            return;
          }
          if (
            lastAudioCodecSwapAttemptRef.current === null ||
            now - lastAudioCodecSwapAttemptRef.current > 3_000
          ) {
            lastAudioCodecSwapAttemptRef.current = now;
            hls.swapAudioCodec();
            hls.recoverMediaError();
            return;
          }
        }
        if (
          RETRYABLE_HLS_ERROR_DETAILS.has(data.details ?? "") &&
          attempt < MAX_HLS_RECOVERY_ATTEMPTS
        ) {
          destroyHls();
          clearRetryTimer();
          hlsRetryTimerRef.current = window.setTimeout(() => {
            attachHls(attempt + 1);
          }, Math.min(2_000, 300 * 2 ** attempt));
          return;
        }
        runtime.bridgePlaybackFatalError(data.details || "HLS playback failed.");
      });
      hlsRef.current = hls;
      hls.loadSource(manifestUrl);
      hls.attachMedia(video);
    };

    // Mount identity is controlled by the playback generation + media mount version.
    // `pendingClientOffsetMs` seeds the initial start position for that mount, but once
    // the stream is attached and the runtime clears the pending offset during recovery,
    // we must not recreate the HLS instance or we'll abort the manifest load loop.
    attachHls();
    return () => {
      invalidateSource();
      cancelled = true;
      destroyHls();
      clearRetryTimer();
    };
  }, [
    controller.attachStrategy,
    controller.mediaMountVersion,
    controller.playbackGeneration,
    playback?.lease.id,
    runtime,
  ]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video || !playback) {
      return;
    }
    if (controller.paused) {
      video.pause();
      return;
    }
    void requestPlaybackStart();
  }, [controller.paused, playback?.lease.id]);

  useEffect(() => {
    const video = videoRef.current;
    if (
      !video ||
      !playback ||
      (playback.session.selectedMethod !== "DIRECT_FILE" && !playback.delivery.variantManifestUrl?.endsWith("/native-vod.m3u8")) ||
      !Number.isFinite(controller.pendingDirectSeekPositionMs) ||
      controller.pendingDirectSeekPositionMs == null
    ) {
      return;
    }
    const targetPositionMs = controller.pendingDirectSeekPositionMs;
    const handleSeeked = () => {
      runtime.bridgeDirectSeekApplied(Math.round(video.currentTime * 1000));
    };
    video.addEventListener("seeked", handleSeeked, { once: true });
    video.currentTime = targetPositionMs / 1000;
    return () => video.removeEventListener("seeked", handleSeeked);
  }, [controller.pendingDirectSeekPositionMs, playback?.lease.id, runtime]);

  const videoBindings: WatchVideoBindings = {
    onError: (event) => {
      if (!sourceReadyRef.current || !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)) return;
      const error = event.currentTarget.error;
      // hls.js supplies its own recovery and error information.
      if (!error || controller.attachStrategy === "hls_js" || error.code === 1) return;
      const message = error.code === 2
        ? "The video connection was interrupted. Reopen the title to reconnect."
        : error.code === 3
          ? "This browser could not decode the stream. Try a lower quality in Playback settings."
          : "This browser could not open the stream. Try Auto or a lower quality in Playback settings.";
      runtime.bridgePlaybackFatalError(message, `media:${error.code}`);
    },
    onLoadedMetadata: (event) => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      const video = event.currentTarget;
      if (playback) video.dataset.playbackLease = playback.lease.id;
      runtime.bridgeMediaMounted();
      video.playbackRate = controller.playbackRate;
      const initialPositionMs = controller.desiredMediaTimeMs ?? controller.pendingClientOffsetMs;
      if (initialPositionMs !== null && Math.abs(video.currentTime * 1000 - initialPositionMs) > 500) {
        video.currentTime = initialPositionMs / 1000;
      }
    },
    onPlay: () => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      runtime.bridgePlaybackStarted();
      onPlaybackActivity();
    },
    onPause: (event) => {
      // load()/source replacement also emits pause; it must not become user intent.
      if (!sourceReadyRef.current || event.currentTarget.readyState === 0 || event.currentTarget.error || event.currentTarget.ended) return;
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      runtime.bridgePlaybackPaused();
      onPlaybackActivity();
    },
    onEnded: () => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      runtime.bridgePlaybackEnded();
      onPlaybackActivity();
    },
    onPlaying: () => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      if (controller.attachStrategy !== "direct_file" && controller.pendingClientOffsetMs !== null) {
        onPlaybackActivity();
        return;
      }
      if (controller.attachStrategy !== "direct_file") {
        runtime.bridgeHlsRecovered();
      } else {
        runtime.bridgePlaybackRecovered();
      }
      onPlaybackActivity();
    },
    onProgress: (event) => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      runtime.bridgeTimeUpdate(
        Math.round(event.currentTarget.currentTime * 1000),
        bufferedRangeEndMs(event.currentTarget),
      );
    },
    onTimeUpdate: (event) => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      runtime.bridgeTimeUpdate(
        Math.round(event.currentTarget.currentTime * 1000),
        bufferedRangeEndMs(event.currentTarget),
      );
      if (
        controller.pendingClientOffsetMs !== null &&
        Math.abs(event.currentTarget.currentTime * 1000 - controller.pendingClientOffsetMs) <= 750
      ) {
        runtime.bridgeHlsRecovered();
      }
    },
  };

  return {
    requestPlaybackStart,
    videoBindings,
    videoRef,
  };
}

function bufferedRangeEndMs(video: HTMLVideoElement): number {
  const ranges = video.buffered;
  if (!ranges || ranges.length === 0) {
    return 0;
  }
  try {
    return Math.round(ranges.end(ranges.length - 1) * 1000);
  } catch {
    return 0;
  }
}
