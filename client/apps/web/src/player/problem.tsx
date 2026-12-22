import { t } from "@volt/web-foundation";
import { useLayoutEffect, useRef, useState } from "react";
import { administratorStop, plainPlaybackError } from "./labels";
import "./player.css";

/** What went wrong in plain words, with a way forward. The technical text is one press away. */
export function PlaybackProblem({ message, savedAt, onRetry, onLowerQuality, onBack }: {
  message: string; savedAt?: string | null; onRetry: () => void; onLowerQuality?: () => void; onBack: () => void;
}) {
  const retry = useRef<HTMLButtonElement>(null);
  const [details, setDetails] = useState(false);
  // In the same step as the button appears, so an early press on a remote is not lost.
  useLayoutEffect(() => { retry.current?.focus({ preventScroll: true }); }, []);
  const stop = administratorStop(message);
  const place = savedAt ? ` ${t("Your place is saved at {time}.", { time: savedAt })}` : "";
  if (stop) return <div className="playback-problem watch-center-error" role="alert" aria-labelledby="playback-problem-title">
    <h2 id="playback-problem-title">{t("Playback was stopped")}</h2>
    {stop.note ? <>
      <p>{t("The server administrator stopped this stream and said:")}</p>
      <blockquote>{stop.note}</blockquote>
      {place && <p>{place.trim()}</p>}
    </> : <p>{t("The server administrator stopped this stream.")}{place}</p>}
    <div className="playback-problem-actions">
      <button ref={retry} type="button" className="player-pill player-pill-primary" onClick={onBack}>{t("Back")}</button>
      <button type="button" className="player-pill" onClick={onRetry}>{t("Play again")}</button>
    </div>
  </div>;
  return <div className="playback-problem watch-center-error" role="alert" aria-labelledby="playback-problem-title">
    <h2 id="playback-problem-title">{t("This won't play right now")}</h2>
    <p>{plainPlaybackError(message)}{place}</p>
    <div className="playback-problem-actions">
      <button ref={retry} type="button" className="player-pill player-pill-primary" onClick={onRetry}>{t("Retry playback")}</button>
      {onLowerQuality && <button type="button" className="player-pill" onClick={onLowerQuality}>{t("Play in lower quality")}</button>}
      <button type="button" className="player-pill" onClick={onBack}>{t("Back")}</button>
    </div>
    <button type="button" className="playback-problem-toggle" aria-expanded={details} onClick={() => setDetails(value => !value)}>{t("Technical details")}</button>
    {details && <pre>{message}</pre>}
  </div>;
}
