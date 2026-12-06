import type { LoadPolicy } from "hls.js";

const PLAYLIST_RETRY_DELAY_MS = 250;
const PLAYLIST_RETRY_LIMIT = 20;

export function withStartupPlaylistRetries(policy: LoadPolicy, isStarting: () => boolean): LoadPolicy {
  const regularRetry = policy.default.errorRetry;
  if (!regularRetry) return policy;

  return {
    default: {
      ...policy.default,
      errorRetry: {
        ...regularRetry,
        shouldRetry(config, retryCount, isTimeout, response, retry) {
          if (!config) return false;

          // hls.js reads the delay from this mount's policy after shouldRetry returns.
          // A 503 from a starting Volt transcode means its playlist is still being written.
          const generating = isStarting() && response?.code === 503;
          config.retryDelayMs = generating ? PLAYLIST_RETRY_DELAY_MS : regularRetry.retryDelayMs;
          config.maxRetryDelayMs = generating ? PLAYLIST_RETRY_DELAY_MS : regularRetry.maxRetryDelayMs;
          if (generating) return retryCount < PLAYLIST_RETRY_LIMIT;
          const allowRetry = retry && retryCount < regularRetry.maxNumRetry;
          return regularRetry.shouldRetry?.(config, retryCount, isTimeout, response, allowRetry) ?? allowRetry;
        },
      },
    },
  };
}
