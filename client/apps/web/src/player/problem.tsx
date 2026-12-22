import { useLayoutEffect, useRef, useState } from "react";
import { plainPlaybackError } from "./labels";
import "./player.css";

/** What went wrong in plain words, with a way forward. The technical text is one press away. */
export function PlaybackProblem({ message, savedAt, onRetry, onLowerQuality, onBack }: {
  message: string; savedAt?: string | null; onRetry: () => void; onLowerQuality?: () => void; onBack: () => void;
}) {
  const retry = useRef<HTMLButtonElement>(null);
  const [details, setDetails] = useState(false);
  // In the same step as the button appears, so an early press on a remote is not lost.
  useLayoutEffect(() => { retry.current?.focus({ preventScroll: true }); }, []);
  return <div className="playback-problem watch-center-error" role="alert" aria-labelledby="playback-problem-title">
    <h2 id="playback-problem-title">This won't play right now</h2>
    <p>{plainPlaybackError(message)}{savedAt ? ` Your place is saved at ${savedAt}.` : ""}</p>
    <div className="playback-problem-actions">
      <button ref={retry} type="button" className="player-pill player-pill-primary" onClick={onRetry}>Retry playback</button>
      {onLowerQuality && <button type="button" className="player-pill" onClick={onLowerQuality}>Play in lower quality</button>}
      <button type="button" className="player-pill" onClick={onBack}>Back</button>
    </div>
    <button type="button" className="playback-problem-toggle" aria-expanded={details} onClick={() => setDetails(value => !value)}>Technical details</button>
    {details && <pre>{message}</pre>}
  </div>;
}
