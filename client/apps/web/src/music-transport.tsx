import { t } from "@volt/web-foundation";
import { useEffect, useRef, useState, type RefObject } from "react";
import { Link } from "react-router-dom";
import type { Album, Track } from "./music-page";
import { isTelevision } from "./device";
import { MusicArtwork } from "./music-artwork";
import "./music-transport.css";

type Props = {
  track: Track | undefined;
  /** The album of `track`. Nothing is named before something plays. */
  album: Album | undefined;
  audio: RefObject<HTMLAudioElement | null>;
  visible: boolean;
  expanded: boolean;
  onExpand: (open: boolean) => void;
  onPlay: () => void;
  onPrevious: () => void;
  onNext: () => void;
  canPrevious: boolean;
  canNext: boolean;
  hasQueue: boolean;
  onShuffle: () => void;
  canShuffle: boolean;
  repeat: "off" | "all" | "one";
  onRepeat: () => void;
  liked: boolean;
  onLike: () => void;
  onQueue: () => void;
  onStop: () => void;
  onError: (message: string) => void;
};

const paths = {
  play: "m7 4 13 8-13 8z",
  pause: "M6 4h4v16H6zm8 0h4v16h-4z",
  previous: "M4 5h2v14H4zm15 0L8 12l11 7z",
  next: "M18 5h2v14h-2zM5 5l11 7-11 7z",
  like: "M20 5a5 5 0 0 0-8 1 5 5 0 0 0-8-1c-2 2-2 5 0 7l8 8 8-8c2-2 2-5 0-7Z",
  shuffle: "M3 6h3c4 0 8 12 12 12h3m-3-3 3 3-3 3M3 18h3c2 0 3-2 4-4m4-4c2-3 3-4 5-4h2m-3-3 3 3-3 3",
  repeat: "M3 11V9a4 4 0 0 1 4-4h13m-3-3 3 3-3 3M21 13v2a4 4 0 0 1-4 4H4m3-3-3 3 3 3",
  queue: "M3 6h18M3 12h14M3 18h8",
  volume: "M3 9h4l5-4v14l-5-4H3zm13-1q4 4 0 8m2-11q7 7 0 14",
  muted: "M3 9h4l5-4v14l-5-4H3zm13 0 6 6m0-6-6 6",
  back: "m5 9 7 7 7-7",
  stop: "M6 6h12v12H6z",
  close: "M6 6l12 12M18 6 6 18",
  lyrics: "M4 4h16v12h-8l-5 4v-4H4zm4 4h8m-8 4h5",
  rewind: "M12 5a8 8 0 1 1-7.6 5.5M12 5l3-3m-3 3 3 3",
  forward: "M12 5a8 8 0 1 0 7.6 5.5M12 5 9 2m3 3L9 8",
  cast: "M3 16a5 5 0 0 1 5 5m-5-10a10 10 0 0 1 10 10M3 7V4h18v14h-5",
};

export function Icon({ name }: { name: keyof typeof paths }) {
  const solid = ["play", "pause", "previous", "next"].includes(name);
  return <svg viewBox="0 0 24 24" aria-hidden="true" fill={solid ? "currentColor" : "none"} stroke={solid ? "none" : "currentColor"} strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round"><path d={paths[name]} /></svg>;
}

export function Action({ name, icon, onClick, disabled, pressed, className = "" }: {
  name: string; icon: keyof typeof paths; onClick: () => void;
  disabled?: boolean; pressed?: boolean; className?: string;
}) {
  return <button type="button" className={`mt-action ${className}`} title={name} aria-label={name} aria-pressed={pressed} disabled={disabled} onClick={onClick}><Icon name={icon} /></button>;
}

function clock(seconds: number) {
  const total = Math.max(0, Math.floor(seconds));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

const mediaEvents = ["play", "playing", "pause", "ended", "emptied", "error", "loadedmetadata", "durationchange", "timeupdate", "volumechange"];
const idle = { playing: false, position: 0, duration: 0, volume: 1, muted: false, canCast: false };

type PickerAudio = HTMLAudioElement & {
  webkitShowPlaybackTargetPicker?: () => void;
  webkitCurrentPlaybackTargetIsWireless?: boolean;
};

function directMusicSource(source: string | undefined) {
  if (!source) return false;
  try {
    const url = new URL(source, document.baseURI);
    return url.origin === location.origin && /^\/media\/music\/[^/]+\/[^/]+$/.test(url.pathname);
  } catch { return false; }
}

export function useAudioState(audio: Props["audio"]) {
  const [state, setState] = useState(idle);
  const bound = useRef<HTMLAudioElement | null>(null);
  const detach = useRef<() => void>(() => {});
  // A queue can contain the same track twice. Follow the actual audio element
  // even when its React key changes independently of the track id.
  useEffect(() => {
    const node = audio.current;
    if (node === bound.current) return;
    detach.current();
    bound.current = node;
    if (!node) { setState(idle); return; }
    const target = node as PickerAudio;
    const remote = node.remote;
    let canCast = !node.disableRemotePlayback && (typeof remote?.prompt === "function" || typeof target.webkitShowPlaybackTargetPicker === "function");
    let active = true;
    let watcher: number | undefined;
    const sync = () => setState({
      playing: !node.paused && !node.ended && !node.error,
      position: Number.isFinite(node.currentTime) ? node.currentTime : 0,
      duration: Number.isFinite(node.duration) ? node.duration : 0,
      volume: node.volume, muted: node.muted, canCast,
    });
    sync();
    for (const event of mediaEvents) node.addEventListener(event, sync);
    const availability = (available: boolean) => {
      if (!active) return;
      canCast = !node.disableRemotePlayback && (available || remote?.state === "connected" || target.webkitCurrentPlaybackTargetIsWireless === true);
      sync();
    };
    const safariAvailability = (event: Event) => availability((event as Event & { availability?: string }).availability === "available");
    if (canCast && typeof remote?.watchAvailability === "function") {
      void remote.watchAvailability(availability).then(id => {
        if (active) watcher = id;
        else void remote.cancelWatchAvailability(id).catch(() => {});
      }).catch(() => { /* Some platforms allow the picker but cannot enumerate receivers. */ });
    }
    node.addEventListener("webkitplaybacktargetavailabilitychanged", safariAvailability);
    detach.current = () => {
      active = false;
      for (const event of mediaEvents) node.removeEventListener(event, sync);
      node.removeEventListener("webkitplaybacktargetavailabilitychanged", safariAvailability);
      if (watcher !== undefined) void remote.cancelWatchAvailability(watcher).catch(() => {});
    };
  });
  useEffect(() => () => { detach.current(); bound.current = null; }, []);
  return state;
}

export function MusicTransport(props: Props) {
  const { track, album, audio, visible, expanded, onExpand } = props;
  const television = isTelevision(navigator.userAgent);
  const media = useAudioState(audio);
  const [phone, setPhone] = useState(() => window.matchMedia?.("(max-width: 700px)").matches ?? false);
  const [lyricsOpen, setLyricsOpen] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const expandButton = useRef<HTMLButtonElement>(null);
  const dismissButton = useRef<HTMLButtonElement>(null);
  const full = Boolean(phone && visible && expanded && track);

  useEffect(() => {
    const query = window.matchMedia?.("(max-width: 700px)");
    if (!query) return;
    const update = () => setPhone(query.matches);
    update();
    query.addEventListener?.("change", update);
    return () => query.removeEventListener?.("change", update);
  }, []);
  useEffect(() => {
    const node = dialog.current;
    if (!full || !node) return;
    node.showModal();
    dismissButton.current?.focus();
    return () => { node.close(); expandButton.current?.focus(); };
  }, [full]);
  useEffect(() => { setLyricsOpen(false); }, [track?.id, visible]);

  if (!track && !visible) return null;
  const title = track?.title ?? t("No track selected");
  const artist = track?.artist || album?.artist;
  const duration = media.duration || (track?.durationMs ?? 0) / 1000;
  const position = Math.min(media.position, duration);
  const format = track?.format?.toUpperCase();
  const quality = [format, track?.bitrateKbps && `${track.bitrateKbps} kbps`].filter(Boolean).join(" · ");
  const badge = [format === "FLAC" || format === "ALAC" ? t("Lossless") : format, directMusicSource(track?.streamUrl) && t("Direct play")].filter(Boolean).join(" · ");
  async function pickOutput() {
    const node = audio.current as PickerAudio | null;
    if (!node || node.disableRemotePlayback) return;
    try {
      if (typeof node.remote?.prompt === "function") await node.remote.prompt();
      else node.webkitShowPlaybackTargetPicker?.();
    } catch (error) {
      if (audio.current !== node || (error instanceof DOMException && ["AbortError", "NotAllowedError"].includes(error.name))) return;
      props.onError(t("The audio output picker could not connect. Check that the receiver is available and try again."));
    }
  }
  const cast = track && media.canCast && <Action name={t("Cast music")} icon="cast" onClick={() => void pickOutput()} />;
  const play = () => {
    const node = audio.current;
    if (!track) { props.onPlay(); return; }
    if (!node) return;
    if (!node.paused) { node.pause(); return; }
    void node.play().catch((error: unknown) => {
      if (audio.current === node && !(error instanceof DOMException && error.name === "AbortError")) props.onError(t("This track could not be played. Check the server connection and audio format."));
    });
  };
  const playButton = <Action name={media.playing ? t("Pause") : t("Play")} icon={media.playing ? "pause" : "play"} className="mt-play" onClick={play} disabled={!props.hasQueue} />;
  const stop = <Action name={t("Stop music and clear queue")} icon="stop" onClick={props.onStop} disabled={!track} />;
  const cover = <div className="mt-cover"><MusicArtwork album={album} /></div>;
  const identity = <div className="mt-identity"><strong>{title}</strong>{artist && <small>{artist}</small>}</div>;
  const like = <Action name={t("Like track")} icon="like" onClick={props.onLike} pressed={props.liked} disabled={!track} className="mt-like" />;
  if (!visible) return <aside className="studio-transport mt-floating" aria-label={t("Music player")}>{cover}<div>{identity}<Link to="/player/music">{t("Open music")}</Link></div>{playButton}{stop}</aside>;

  if (phone && !full) return track ? <aside className="studio-transport mt-mini" aria-label={t("Music player")}>
    <button className="mt-expand" type="button" ref={expandButton} aria-label={t("Open Now Playing: {title}", { title })} onClick={() => onExpand(true)}>{cover}{identity}</button>{playButton}
  </aside> : props.hasQueue ? <aside className="studio-transport mt-mini" aria-label={t("Music player")}>
    <Action name={t("Queue")} icon="queue" onClick={props.onQueue} />{playButton}
  </aside> : null;

  const panel = <>
    <header className="mt-header">{full && <button className="mt-action" ref={dismissButton} aria-label={t("Back to album")} onClick={() => onExpand(false)}><Icon name="back" /></button>}<span>{t("Now playing")}</span>{full && cast}</header>
    {cover}{identity}{like}
    <div className="mt-timeline"><time>{clock(position)}</time><input type="range" aria-label={t("Seek")} aria-valuetext={t("{time} of {total}", { time: clock(position), total: clock(duration) })} min={0} max={duration || 1} step="any" value={position} disabled={!track || !duration} onChange={e => { if (audio.current) audio.current.currentTime = Number(e.target.value); }} /><small>{quality}</small><time>{duration ? `−${clock(duration - position)}` : "—"}</time></div>
    <div className="mt-controls">
      <Action name={t("Shuffle upcoming")} icon="shuffle" disabled={!props.canShuffle} onClick={props.onShuffle} />
      <Action name={t("Previous")} icon="previous" disabled={!props.canPrevious} onClick={props.onPrevious} />
      {playButton}
      <Action name={t("Next")} icon="next" disabled={!props.canNext} onClick={props.onNext} />
      <Action name={props.repeat === "one" ? t("Repeat one") : props.repeat === "all" ? t("Repeat all") : t("Repeat off")} icon="repeat" pressed={props.repeat !== "off"} className={props.repeat === "one" ? "mt-repeat-one" : ""} disabled={!track} onClick={props.onRepeat} />
    </div>
    <div className="mt-tools">
      {badge && <small className="mt-badge">{badge}</small>}
      {!full && cast}
      {track?.lyrics && <Action name={t("Lyrics")} icon="lyrics" pressed={lyricsOpen} onClick={() => setLyricsOpen(!lyricsOpen)} />}
      <Action name={t("Queue")} icon="queue" disabled={!props.hasQueue} onClick={() => { if (full) onExpand(false); props.onQueue(); }} />
      {!television && <div className="mt-volume"><Action name={media.muted ? t("Unmute") : t("Mute")} icon={media.muted || !media.volume ? "muted" : "volume"} disabled={!track} onClick={() => { if (audio.current) audio.current.muted = !audio.current.muted; }} />
        <input aria-label={t("Volume")} type="range" min="0" max="1" step=".01" disabled={!track} value={media.muted ? 0 : media.volume} onChange={e => { if (audio.current) { audio.current.muted = false; audio.current.volume = Number(e.target.value); } }} /></div>}
      {stop}
    </div>
    {lyricsOpen && track?.lyrics && <section className="mt-lyrics" aria-label={t("Lyrics")}><h3>{t("Lyrics")}</h3><p>{track.lyrics}</p></section>}
  </>;
  return full ? <dialog ref={dialog} className="studio-transport mt-full" aria-label={t("Now playing")} onCancel={event => { event.preventDefault(); onExpand(false); }}>{panel}</dialog>
    : <aside className="studio-transport mt-dock" aria-label={t("Music player")}>{panel}</aside>;
}
