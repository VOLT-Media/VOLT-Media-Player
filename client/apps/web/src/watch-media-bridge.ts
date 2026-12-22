import type { ComponentPropsWithoutRef, RefObject } from "react";
import { useEffect, useEffectEvent, useRef } from "react";
import Hls from "hls.js";
import { withStartupPlaylistRetries } from "./hls-startup";
import { waitForNativePlaylist } from "./native-playback";
import { managedWatchStreams } from "./runtime/adapters";
import { attachNativeVideo, setNativeAudioOrdinal } from "./native-video";
import { administratorStop } from "./player/labels";
import { syncPlay } from "./sync-play";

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
const PLAYBACK_HEARTBEAT_MS = 15_000;
const START_TOLERANCE_MS = 1_500;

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
  const playRequestVersionRef = useRef(0);
  const hlsRetryTimerRef = useRef<number | null>(null);
  const activePlaybackGenerationRef = useRef(controller.playbackGeneration);
  const activeMediaMountVersionRef = useRef(controller.mediaMountVersion);
  const lastMediaRecoveryAttemptRef = useRef<number | null>(null);
  const lastAudioCodecSwapAttemptRef = useRef<number | null>(null);
  const leaseRecoveryAttemptedRef = useRef(false);
  const deferredNetworkRecoveryRef = useRef<{ leaseId: string; positionMs: number } | null>(null);
  const heartbeatInFlightRef = useRef(false);
  // Where the attached source has to start. The runtime forgets its own copy as soon
  // as the element reports `play`, which happens before the media has loaded.
  const startTargetRef = useRef<{ positionMs: number; retried: boolean } | null>(null);
  const convertedRef = useRef(false);
  const stoppedSessionRef = useRef<string | null>(null);
  const playback = controller.playback;
  const nativeVod = playback?.delivery.variantManifestUrl?.endsWith("/native-vod.m3u8");

  useEffect(() => {
    activePlaybackGenerationRef.current = controller.playbackGeneration;
    activeMediaMountVersionRef.current = controller.mediaMountVersion;
  }, [controller.mediaMountVersion, controller.playbackGeneration]);

  // The runtime clears its error whenever the media reports progress, so nothing the
  // element says after a stop may reach it, or the message would vanish.
  const wasStopped = () => stoppedSessionRef.current !== null && stoppedSessionRef.current === playback?.session.id;

  const bridgeEventIsCurrent = useEffectEvent(
    (playbackGeneration: number, mediaMountVersion: number) =>
      !wasStopped() &&
      activePlaybackGenerationRef.current === playbackGeneration &&
      activeMediaMountVersionRef.current === mediaMountVersion,
  );

  const deferPlaybackRecovery = useEffectEvent((leaseId: string) => {
    if (!controller.paused || playback?.lease.id !== leaseId) return false;
    if (deferredNetworkRecoveryRef.current?.leaseId !== leaseId) {
      deferredNetworkRecoveryRef.current = { leaseId, positionMs: controller.logicalPositionMs };
    }
    return true;
  });

  const fatal = Boolean(controller.error && !controller.error.recoverable);
  const stopReported = fatal && administratorStop(controller.error?.message) !== null;
  const playbackSessionId = playback?.session.id;

  const detachStoppedMedia = useEffectEvent(() => {
    const video = videoRef.current;
    stoppedSessionRef.current = playbackSessionId ?? null;
    if (!video) return;
    sourceReadyRef.current = false;
    sourceVersionRef.current++;
    playRequestVersionRef.current++;
    deferredNetworkRecoveryRef.current = null;
    if (hlsRetryTimerRef.current !== null) window.clearTimeout(hlsRetryTimerRef.current);
    hlsRetryTimerRef.current = null;
    managedWatchStreams.delete(video);
    hlsRef.current?.destroy();
    hlsRef.current = null;
    video.pause();
    video.removeAttribute("src");
    try {
      video.load();
    } catch {
      // jsdom does not implement media loading.
    }
  });

  /** An administrator ended this stream. It must stay ended until the viewer asks again. */
  const endStoppedPlayback = useEffectEvent((sessionId: string, message: string) => {
    const stop = administratorStop(message);
    if (!stop) return false;
    // A late answer about an earlier stream says nothing about this one.
    if (sessionId === playbackSessionId) {
      detachStoppedMedia();
      runtime.bridgePlaybackFatalError(stop.reason);
    }
    return true;
  });

  useEffect(() => syncPlay.onMessage(({ MessageType, Data }) => {
    if (MessageType === "VoltStreamStopped") endStoppedPlayback(String(Data?.PlaybackSessionId), String(Data?.Reason));
  }), []);

  /** Starts a new stream in place of one the server dropped. `confirmed` means the server
   * already said why it is gone; otherwise ask first, in case an administrator ended it. */
  const recoverPlaybackLease = useEffectEvent((leaseId: string, resumeRequested = false, confirmed = false) => {
    if (fatal || wasStopped() || (!resumeRequested && controller.paused) || playback?.lease.id !== leaseId || leaseRecoveryAttemptedRef.current || !videoRef.current) {
      return false;
    }
    const generation = controller.playbackGeneration;
    const deferred = deferredNetworkRecoveryRef.current;
    const positionMs = deferred?.leaseId === leaseId ? deferred.positionMs : controller.logicalPositionMs;
    leaseRecoveryAttemptedRef.current = true;
    runtime.bridgePlaybackRecovering("Reconnecting stream…");
    const recover = async () => {
      if (!confirmed && playbackSessionId) {
        try {
          await runtime.reportPlaybackProgress({ playbackSessionId, positionMs, isPaused: controller.paused && !resumeRequested });
        } catch (error) {
          if (endStoppedPlayback(playbackSessionId, errorText(error))) {
            leaseRecoveryAttemptedRef.current = false;
            return;
          }
        }
        if (activePlaybackGenerationRef.current !== generation || !videoRef.current) return;
      }
      await runtime.recoverPlaybackLease(leaseId, positionMs);
    };
    void recover().catch(error => {
      if (activePlaybackGenerationRef.current === generation && videoRef.current) {
        leaseRecoveryAttemptedRef.current = false;
        runtime.bridgePlaybackFatalError(String(error));
      }
    });
    return true;
  });

  const reportPlayback = useEffectEvent(async (resumeRequested = false, requestIsCurrent: () => boolean = () => true) => {
    if (!playback?.session.id || fatal || wasStopped() || controller.phase === "stopped") return false;
    const { id: leaseId } = playback.lease;
    const sessionId = playback.session.id;
    try {
      const result = await runtime.reportPlaybackProgress({
        playbackSessionId: sessionId,
        positionMs: controller.logicalPositionMs,
        isPaused: controller.paused && !resumeRequested,
      }) as { reportPlaybackProgress?: { activeLeaseId?: string | null } };
      return requestIsCurrent() && result?.reportPlaybackProgress?.activeLeaseId === null &&
        recoverPlaybackLease(leaseId, resumeRequested, true);
    } catch (error) {
      const message = errorText(error);
      if (endStoppedPlayback(sessionId, message)) return true;
      if (requestIsCurrent() &&
          (message === "playback session has already ended" || message === "playback session not found")) {
        return recoverPlaybackLease(leaseId, resumeRequested, true);
      }
      return false;
    }
  });

  useEffect(() => {
    if (!playbackSessionId) return;
    void reportPlayback();
  }, [playbackSessionId, controller.paused]);

  useEffect(() => {
    if (!playbackSessionId) return;
    const timer = window.setInterval(() => {
      if (heartbeatInFlightRef.current) return;
      heartbeatInFlightRef.current = true;
      void reportPlayback().finally(() => { heartbeatInFlightRef.current = false; });
    }, PLAYBACK_HEARTBEAT_MS);
    return () => window.clearInterval(timer);
  }, [playbackSessionId]);

  const requestPlaybackStart = useEffectEvent(async (userRequested = false) => {
    const video = videoRef.current;
    if (!video || stopReported || wasStopped()) {
      return;
    }
    const failedLease = deferredNetworkRecoveryRef.current?.leaseId;
    if (userRequested && failedLease && recoverPlaybackLease(failedLease, true)) return;
    if (!sourceReadyRef.current) {
      if (userRequested && controller.paused) runtime.togglePause();
      return;
    }
    if (!video.paused && !userRequested) return;
    const version = sourceVersionRef.current;
    const requestVersion = ++playRequestVersionRef.current;
    const requestIsCurrent = () => version === sourceVersionRef.current &&
      requestVersion === playRequestVersionRef.current;
    // Verify sessions on explicit resume even if the browser can play buffered frames.
    const validation = userRequested && controller.paused
      ? reportPlayback(true, requestIsCurrent) : undefined;
    try {
      await video.play();
    } catch (error) {
      if (!requestIsCurrent()) return;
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
      if (await validation) return;
      if (!requestIsCurrent()) return;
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
      managedWatchStreams.delete(video);
      sourceReadyRef.current = false;
      playRequestVersionRef.current++;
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
    // On the Android TV app the native player takes the stream; the element mirrors it.
    if (attachNativeVideo(video)) {
      const selected = playback?.session.selectedAudioTrackIndex;
      setNativeAudioOrdinal(playback?.session.selectedMethod === "DIRECT_FILE" && selected != null
        ? (playback.audioTracks ?? []).findIndex(track => track.streamIndex === selected) : -1);
    }
    lastMediaRecoveryAttemptRef.current = null;
    lastAudioCodecSwapAttemptRef.current = null;
    // Direct files and native VOD share the title's own timeline, so the logical
    // position is the media position. Other streams start at an offset in their lease.
    const startMs = controller.desiredMediaTimeMs ??
      (controller.attachStrategy === "direct_file" || nativeVod ? controller.logicalPositionMs : null);
    startTargetRef.current = playback && startMs != null && startMs > 0 ? { positionMs: startMs, retried: false } : null;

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
        const startAt = startTargetRef.current ? startTargetRef.current.positionMs / 1000 : null;
        const native = Boolean(video.dataset.nativeVideo);
        // The native player takes its start with the source. A browser element accepts
        // one once a source is selected, and opens the file there instead of at 0:00.
        if (native && startAt !== null) video.currentTime = startAt;
        video.src = resolvePlaybackUrl(playback.delivery.fileUrl);
        if (!native && startAt !== null) video.currentTime = startAt;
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
      const attachNativeSource = () => {
        if (!bridgeCurrent() || prepareAbort.signal.aborted) return false;
        video.src = manifestUrl;
        video.load();
        sourceReadyRef.current = true;
        runtime.bridgeManifestParsed();
        return true;
      };

      // The server writes the complete native VOD playlist before returning the lease.
      // Attach the master immediately so the browser can request its first segment.
      if (nativeVod) {
        attachNativeSource();
        return invalidateSource;
      }

      video.load();
      const playlistUrl = playback.delivery.variantManifestUrl
        ? resolvePlaybackUrl(playback.delivery.variantManifestUrl) : manifestUrl;
      runtime.bridgePlaybackRecovering("Preparing stream…");
      void waitForNativePlaylist(playlistUrl, prepareAbort.signal).then(() => {
        if (attachNativeSource()) startAttachedPlayback();
      }).catch(error => {
        if (!prepareAbort.signal.aborted && bridgeCurrent()) {
          if (deferPlaybackRecovery(playback.lease.id)) return;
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
        const expiredLease = data.response?.code === 410 ||
          (data.response?.code === 404 && data.details === "manifestLoadError");
        if ((expiredLease || (data.fatal && data.type === Hls.ErrorTypes.NETWORK_ERROR)) &&
            deferPlaybackRecovery(playback.lease.id)) {
          return;
        }
        if (expiredLease && recoverPlaybackLease(playback.lease.id)) {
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
        console.error("Volt HLS playback failed", data.type, data.details, data.response?.code);
        runtime.bridgePlaybackFatalError(
          data.type === Hls.ErrorTypes.NETWORK_ERROR
            ? "This video stopped because the server stopped sending it. Check that Volt is still running, then try again."
            : "This video could not be played on this device.",
          `hls:${data.details ?? "unknown"}`,
        );
      });
      hlsRef.current = hls;
      managedWatchStreams.set(video, hls);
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
      playRequestVersionRef.current++;
      video.pause();
      return;
    }
    void requestPlaybackStart();
  }, [controller.paused, controller.playbackGeneration, controller.mediaMountVersion, playback?.lease.id]);

  useEffect(() => {
    const video = videoRef.current;
    if (
      !video ||
      !playback ||
      (playback.session.selectedMethod !== "DIRECT_FILE" && !nativeVod) ||
      !Number.isFinite(controller.pendingDirectSeekPositionMs) ||
      controller.pendingDirectSeekPositionMs == null
    ) {
      return;
    }
    const targetPositionMs = controller.pendingDirectSeekPositionMs;
    startTargetRef.current = null;
    const handleSeeked = () => {
      runtime.bridgeDirectSeekApplied(Math.round(video.currentTime * 1000));
    };
    video.addEventListener("seeked", handleSeeked, { once: true });
    video.currentTime = targetPositionMs / 1000;
    return () => video.removeEventListener("seeked", handleSeeked);
  }, [controller.pendingDirectSeekPositionMs, nativeVod, playback?.lease.id, runtime]);

  // The same answer can come from a change of quality or track. This runs after the source
  // effect above, so a stream that is still being attached is taken away too.
  useEffect(() => {
    if (stopReported) detachStoppedMedia();
  }, [stopReported, controller.playbackGeneration, controller.mediaMountVersion]);

  /** Some files claim a format the device then cannot play. Convert once before giving up. */
  const convertInstead = () => {
    if (controller.attachStrategy !== "direct_file" || controller.qualityPreference === "direct" || convertedRef.current) return false;
    convertedRef.current = true;
    const generation = controller.playbackGeneration;
    runtime.bridgePlaybackRecovering("Converting this file…");
    void runtime.setPlaybackQuality("convert").catch(error => {
      if (activePlaybackGenerationRef.current === generation) runtime.bridgePlaybackFatalError(String(error));
    });
    return true;
  };

  /** True until the source reaches the place it was asked to start from. Its earlier
   * positions are not the viewer's, and saving one would lose their place. */
  const startIsPending = (video: HTMLVideoElement) => {
    const target = startTargetRef.current;
    if (!target) return false;
    if (video.currentTime * 1000 < target.positionMs - START_TOLERANCE_MS) return true;
    startTargetRef.current = null;
    return false;
  };

  const videoBindings: WatchVideoBindings = {
    onError: (event) => {
      if (!sourceReadyRef.current || !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)) return;
      const error = event.currentTarget.error;
      // hls.js supplies its own recovery and error information.
      if (!error || controller.attachStrategy === "hls_js" || error.code === 1) return;
      if (error.code === 2 && playback && deferPlaybackRecovery(playback.lease.id)) return;
      if (error.code === 2) void reportPlayback();
      if ((error.code === 3 || error.code === 4) && convertInstead()) return;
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
      const initialPositionMs = startTargetRef.current?.positionMs ?? controller.desiredMediaTimeMs ?? controller.pendingClientOffsetMs;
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
      if (!sourceReadyRef.current || !event.currentTarget.paused || event.currentTarget.readyState === 0 || event.currentTarget.error || event.currentTarget.ended) return;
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
    onPlaying: (event) => {
      if (
        !bridgeEventIsCurrent(controller.playbackGeneration, controller.mediaMountVersion)
      ) {
        return;
      }
      leaseRecoveryAttemptedRef.current = false;
      if (startIsPending(event.currentTarget)) {
        const target = startTargetRef.current;
        if (target && !target.retried) {
          target.retried = true;
          event.currentTarget.currentTime = target.positionMs / 1000;
          return;
        }
        // The source cannot seek; follow it rather than freeze the timeline.
        startTargetRef.current = null;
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
      if (startIsPending(event.currentTarget)) return;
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
      if (startIsPending(event.currentTarget)) return;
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
    requestPlaybackStart: () => requestPlaybackStart(true),
    videoBindings,
    videoRef,
  };
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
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
