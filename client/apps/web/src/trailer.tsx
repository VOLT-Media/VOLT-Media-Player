import { t } from "@volt/web-foundation";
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
  // A button that can never be pressed is noise: show it only once there is (or
  // soon will be) a trailer to watch.
  if (state === "CHECKING" || state === "UNAVAILABLE") return null;
  const pending = state === "PREPARING";
  const label = pending ? t("Preparing trailer…") : state === "ERROR" ? t("Retry trailer") : t("Trailer");
  return <><button ref={trigger} className="secondary-button trailer-button" data-hero-trailer={hero || undefined}
    disabled={pending} aria-busy={pending}
    onClick={() => state === "ERROR" ? setRetry(value => value + 1) : setOpen(true)}><span aria-hidden="true">▷</span> {label}</button>
    {open ? createPortal(<TrailerDialog key={titleRef} runtime={runtime} titleRef={titleRef} title={title} onClose={() => {setOpen(false); trigger.current?.focus();}} />, document.body) : null}</>;
}

export function TrailerDialog({runtime, titleRef, title, onClose}: {runtime: VoltRuntimeLike; titleRef: string; title: string; onClose: () => void}) {
  const close = useRef<HTMLButtonElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const transport = useRef<HTMLButtonElement>(null);
  const television = isTelevision(navigator.userAgent);
  const [url, setUrl] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [message, setMessage] = useState(t("Getting your trailer ready…"));
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    setUrl(null);setPlaying(false);setFailed(false);setMessage(t("Getting your trailer ready…"));
    let timer: ReturnType<typeof setTimeout> | undefined;
    const started = Date.now();
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    close.current?.focus();
    async function prepare() {
      try {
        if (!runtime.prepareTrailer) throw new Error(t("Update this client to watch trailers."));
        const result = (await runtime.prepareTrailer(titleRef)).prepareTrailer;
        if (!active) return;
        if (result.state === "READY" && result.streamUrl?.startsWith("/media/trailers/")) {setUrl(result.streamUrl);return;}
        if (result.state !== "PREPARING") throw new Error(result.message ?? t("A trailer is not available for this title yet."));
        if (Date.now() - started > 300_000) throw new Error(t("The trailer is taking longer than expected. Please try again later."));
        setMessage(result.message ?? t("Getting your trailer ready…"));
        timer = setTimeout(() => void prepare(), 750);
      } catch(error) { if(active) {setFailed(true);setMessage(error instanceof Error ? error.message : t("The trailer could not be loaded."));} }
    }
    void prepare();
    return () => {active = false;clearTimeout(timer);document.body.style.overflow = previousOverflow;};
  }, [runtime, titleRef]);
  function togglePlayback() {
    const media = video.current;
    if (!media) return;
    if (media.paused) void media.play().catch(() => setPlaying(false));
    else media.pause();
  }
  return <div className="trailer-overlay" data-device={television ? "tv" : "desktop"} onClick={event => {if(event.target === event.currentTarget) onClose();}}>
    <div className="trailer-dialog" role="dialog" aria-modal="true" aria-label={t("{title} trailer", { title })} onKeyDown={event => {
      if(event.key === "Escape" || television && isTelevisionBackKey(event)) {event.preventDefault();event.stopPropagation();onClose();}
      if (television && ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)) {
        const media = video.current;
        if (event.key === "ArrowUp") {event.preventDefault();event.stopPropagation();close.current?.focus();}
        else if (event.key === "ArrowDown") {event.preventDefault();event.stopPropagation();transport.current?.focus();}
        else if (media && document.activeElement === transport.current) {
          event.preventDefault();event.stopPropagation();
          if (Number.isFinite(media.duration)) media.currentTime = Math.max(0, Math.min(media.duration, media.currentTime + (event.key === "ArrowRight" ? 10 : -10)));
        }
      }
      if(event.key === "Tab") {const first=close.current, last=(television ? transport.current : video.current) ?? first; if (event.shiftKey && document.activeElement===first) {event.preventDefault();last?.focus();} else if(!event.shiftKey && document.activeElement===last) {event.preventDefault();first?.focus();}}
    }}>
      <header><h2>{title}<small>{t("Trailer")}</small></h2><button ref={close} className="secondary-button" aria-label={t("Close trailer")} onClick={onClose}>×</button></header>
      {url ? <><video ref={video} src={url} controls={!television} autoPlay playsInline preload="metadata" tabIndex={television ? -1 : 0}
        onPlaying={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => setPlaying(false)}
        onError={() => {setUrl(null);setFailed(true);setMessage(t("The trailer could not play. Close this window and try again."));if (television) close.current?.focus();}} />
        {television && <footer className="trailer-transport"><button ref={transport} type="button" className="secondary-button" onClick={togglePlayback}>{playing ? t("Pause trailer") : t("Play trailer")}</button></footer>}</>
        : <div className={`trailer-placeholder${failed ? "" : " trailer-skeleton"}`}><p role={failed ? "alert" : "status"}>{message}</p></div>}
    </div>
  </div>;
}
