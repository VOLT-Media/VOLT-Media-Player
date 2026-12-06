import { isTelevision, isTelevisionBackKey } from "./device";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { VoltRuntimeLike } from "./runtime/module";
import "./trailer.css";

export function TrailerButton({ runtime, titleRef, title, hero = false }: {runtime: VoltRuntimeLike; titleRef: string; title: string; hero?: boolean}) {
  const [open, setOpen] = useState(false);
  const [state, setState] = useState("CHECKING");
  const [retry, setRetry] = useState(0);
  const trigger = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    setState("CHECKING");
    async function warm() {
      try {
        if (!runtime.prepareTrailer) { if (active) setState("UNAVAILABLE"); return; }
        const result = (await runtime.prepareTrailer(titleRef)).prepareTrailer;
        if (!active) return;
        const ready = result.state === "READY" && result.streamUrl?.startsWith("/media/trailers/");
        setState(ready ? "READY" : result.state === "PREPARING" ? "PREPARING" : "UNAVAILABLE");
        if (result.state === "PREPARING") timer = setTimeout(() => void warm(), 1500);
      } catch { if (active) setState("ERROR"); }
    }
    void warm();
    return () => { active = false; clearTimeout(timer); };
  }, [runtime, titleRef, retry]);
  const pending = state === "CHECKING" || state === "PREPARING";
  const label = pending ? "Preparing trailer…" : state === "UNAVAILABLE" ? "No trailer available" : state === "ERROR" ? "Retry trailer" : "Trailer";
  return <><button ref={trigger} className="secondary-button trailer-button" data-hero-trailer={hero || undefined}
    disabled={pending || state === "UNAVAILABLE"} aria-busy={pending}
    title={state === "UNAVAILABLE" ? "Volt will check for a trailer again automatically." : undefined}
    onClick={() => state === "ERROR" ? setRetry(value => value + 1) : setOpen(true)}><span aria-hidden="true">▷</span> {label}</button>
    {open ? createPortal(<TrailerDialog key={titleRef} runtime={runtime} titleRef={titleRef} title={title} onClose={() => {setOpen(false); trigger.current?.focus();}} />, document.body) : null}</>;
}

export function TrailerDialog({runtime, titleRef, title, onClose}: {runtime: VoltRuntimeLike; titleRef: string; title: string; onClose: () => void}) {
  const dialog = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [message, setMessage] = useState("Getting your trailer ready…");
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    setUrl(null);setFailed(false);setMessage("Getting your trailer ready…");
    let timer: ReturnType<typeof setTimeout> | undefined;
    const started = Date.now();
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    close.current?.focus();
    async function prepare() {
      try {
        if (!runtime.prepareTrailer) throw new Error("Update this client to watch trailers.");
        const result = (await runtime.prepareTrailer(titleRef)).prepareTrailer;
        if (!active) return;
        if (result.state === "READY" && result.streamUrl?.startsWith("/media/trailers/")) {setUrl(result.streamUrl);return;}
        if (result.state !== "PREPARING") throw new Error(result.message ?? "A trailer is not available for this title yet.");
        if (Date.now() - started > 300_000) throw new Error("The trailer is taking longer than expected. Please try again later.");
        setMessage(result.message ?? "Getting your trailer ready…");
        timer = setTimeout(() => void prepare(), 750);
      } catch(error) { if(active) {setFailed(true);setMessage(error instanceof Error ? error.message : "The trailer could not be loaded.");} }
    }
    void prepare();
    return () => {active = false;clearTimeout(timer);document.body.style.overflow = previousOverflow;};
  }, [runtime, titleRef]);
  return <div className="trailer-overlay" data-device={isTelevision(navigator.userAgent) ? "tv" : "desktop"} onClick={event => {if(event.target === event.currentTarget) onClose();}}>
    <div ref={dialog} className="trailer-dialog" role="dialog" aria-modal="true" aria-label={`${title} trailer`} onKeyDown={event => {
      if(event.key === "Escape" || isTelevision(navigator.userAgent) && isTelevisionBackKey(event)) {event.preventDefault();event.stopPropagation();onClose();}
      if (isTelevision(navigator.userAgent) && ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter"].includes(event.key)) {
        const video = dialog.current?.querySelector("video");
        if (event.key === "ArrowUp") {event.preventDefault();event.stopPropagation();close.current?.focus();}
        else if (event.key === "ArrowDown") {event.preventDefault();event.stopPropagation();video?.focus();}
        else if (video && document.activeElement === video) {
          event.preventDefault();event.stopPropagation();
          if (event.key === "Enter") {if(video.paused) void video.play().catch(() => setMessage("Press Play to start the trailer.")); else video.pause();}
          else if (Number.isFinite(video.duration)) video.currentTime = Math.max(0, Math.min(video.duration, video.currentTime + (event.key === "ArrowRight" ? 10 : -10)));
        }
      }
      if(event.key === "Tab") {const items = dialog.current?.querySelectorAll<HTMLElement>("button,video"); const first=items?.[0], last=items?.[items.length-1]; if (event.shiftKey && document.activeElement===first) {event.preventDefault();last?.focus();} else if(!event.shiftKey && document.activeElement===last) {event.preventDefault();first?.focus();}}
    }}>
      <header><h2>{title}<small>Trailer</small></h2><button ref={close} className="secondary-button" aria-label="Close trailer" onClick={onClose}>×</button></header>
      {url ? <video src={url} controls autoPlay playsInline preload="metadata" tabIndex={0} onError={() => {setUrl(null);setFailed(true);setMessage("The trailer could not play. Close this window and try again.");}} /> : <div className={`trailer-placeholder${failed ? "" : " trailer-skeleton"}`}><p role={failed ? "alert" : "status"}>{message}</p></div>}
    </div>
  </div>;
}
