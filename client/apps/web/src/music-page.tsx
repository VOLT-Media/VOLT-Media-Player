import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { createPortal } from "react-dom";
import { resolveBrowserEndpoint, type AuthSnapshot, t, plural, msg } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "./runtime/adapters";
import { MusicArtwork } from "./music-artwork";
import { MusicTransport } from "./music-transport";
import { useMusicMediaSession } from "./music-media-session";
import "./music-studio.css";
import { BrowseSkeleton } from "./loading";
import { isTelevision } from "./device";

export type Track = { id: string; title: string; artist: string; durationMs: number | null; streamUrl: string; format: string; bitrateKbps: number | null; lyrics: string | null };
export type Album = { id: string; title: string; artist: string; artworkUrl: string | null; tracks: Track[] };
const query = "query MusicAlbums { musicAlbums { id title artist artworkUrl tracks { id title artist durationMs streamUrl format bitrateKbps lyrics } } }";

/** How long an album is. Under a minute it counts seconds, because "0 min" says nothing. */
function albumLength(tracks: Track[]) {
  const seconds = Math.round(tracks.reduce((sum, track) => sum + (track.durationMs ?? 0), 0) / 1000);
  return seconds < 60 ? t("{seconds} sec", { seconds }) : t("{minutes} min", { minutes: Math.round(seconds / 60) });
}

function time(milliseconds: number | null) {
  if (milliseconds == null) return "—";
  const seconds = Math.floor(milliseconds / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

type SavedMusic = { likes: string[]; playlists: Record<string,string[]> };
/** What each part of the music page is called. */
const SECTION_NAMES = {
  Home: msg("Home"), Artists: msg("Artists"), Albums: msg("Albums"), Songs: msg("Songs"), "Liked songs": msg("Liked songs"), Playlist: msg("Playlist"), Album: msg("Album"),
};
/** What Music shows. It lives in the history entry, so Back returns from an album to the list it was opened from. */
type MusicView = { section: "Home" | "Artists" | "Albums" | "Songs" | "Liked songs" | "Playlist" | "Album"; album?: string; artist?: string; playlist?: string };
const MUSIC_ROUTE = "/player/music";

const emptySaved: SavedMusic = { likes: [], playlists: {} };

export function MusicPage({ auth, visible = true, audioRef }: {
  auth: AuthSnapshot;
  visible?: boolean;
  audioRef?: RefObject<HTMLAudioElement | null>;
}) {
  const location = useLocation();
  const [homeSlot,setHomeSlot] = useState<HTMLElement | null>(null);
  useEffect(() => {
    if (location.pathname.replace(/\/$/,"") !== "/player" || !window.matchMedia) { setHomeSlot(null); return; }
    const media = window.matchMedia("(max-width: 700px)");
    const update = () => setHomeSlot(media.matches ? document.getElementById("home-music-slot") : null);
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.body,{subtree:true,childList:true});
    media.addEventListener?.("change",update);
    return () => { observer.disconnect(); media.removeEventListener?.("change",update); };
  },[location.pathname]);
  const [albums, setAlbums] = useState<Album[] | null>(null);
  const [retry, setRetry] = useState(0);
  const [error, setError] = useState("");
  const [queue, setQueue] = useState<Track[]>([]);
  const [index, setIndex] = useState(-1);
  const [queueOpen, setQueueOpen] = useState(false);
  const [repeat, setRepeat] = useState<"off" | "all" | "one">("off");
  const [expanded, setExpanded] = useState(false);
  const navigate = useNavigate();
  const requested = (location.state as { music?: MusicView } | null)?.music ?? { section: "Home" };
  const album = albums?.find(item => item.id === requested.album);
  // An album that has left the library leads to Home instead of to another album.
  const view: MusicView = albums && requested.section === "Album" && !album ? { section: "Home" } : requested;
  const { section, artist = null, playlist: activePlaylist = "" } = view;
  function show(next: MusicView) {
    setLibraryOpen(false);
    if (JSON.stringify(next) !== JSON.stringify(view)) navigate(MUSIC_ROUTE, { state: { music: next } });
  }
  const [creating, setCreating] = useState(false);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const playlistInput = useRef<HTMLInputElement>(null);
  useEffect(() => { if (creating) playlistInput.current?.focus(); }, [creating]);
  useEffect(() => { if (!visible) { setExpanded(false); setQueueOpen(false); } }, [visible]);
  const opened = visible || Boolean(homeSlot);
  const [playlistName, setPlaylistName] = useState("");
  const storageKey = "volt.music.v1/" + auth.viewer?.profile.id;
  const [saved, setSaved] = useState<SavedMusic>(() => {
    try {
      const value = JSON.parse(localStorage.getItem(storageKey) ?? "null");
      return Array.isArray(value?.likes) && value?.playlists && typeof value.playlists === "object" ? value : emptySaved;
    } catch { return emptySaved; }
  });
  const localAudio = useRef<HTMLAudioElement>(null);
  const audio = audioRef ?? localAudio;
  const track = queue[index];
  const tracksById = useMemo(() => new Map(albums?.flatMap(item => item.tracks.map(t => [t.id,t] as const))), [albums]);
  const albumByTrack = useMemo(() => new Map(albums?.flatMap(item => item.tracks.map(t => [t.id,item] as const))), [albums]);
  const isPhone = () => window.matchMedia?.("(max-width: 700px)")?.matches ?? false;
  function like(id: string) {
    save({...saved, likes: saved.likes.includes(id) ? saved.likes.filter(value => value !== id) : [...saved.likes, id]});
  }
  function chooseAlbum(item: Album) {
    setExpanded(false);
    show({ section: "Album", album: item.id });
  }
  function save(next: SavedMusic) {
    setSaved(next);
    try { localStorage.setItem(storageKey, JSON.stringify(next)); }
    catch { setError(t("The selection is available for this session. Device storage could not be updated.")); }
  }
  function playSaved(ids: string[]) {
    const tracks = ids.flatMap(id => tracksById.get(id) ?? []);
    if (tracks.length) playAlbum(tracks, 0);
  }
  function stopMusic() { setQueue([]); setIndex(-1); setExpanded(false); setPlaying(false); }
  function advance() {
    if (index + 1 < queue.length) setIndex(index + 1);
    else if (repeat === "all") { setIndex(0); if (queue.length === 1) { audio.current!.currentTime = 0; void audio.current!.play().catch(() => {}); } }
  }
  function shuffleUpcoming() {
    const pending = queue.slice(index + 1);
    for (let i = pending.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [pending[i], pending[j]] = [pending[j], pending[i]];
    }
    setQueue([...queue.slice(0, index + 1), ...pending]);

  }
  useEffect(() => {
    let current = true;
    if (!opened) return;
    setError("");
    const transport = new BrowserTransportAdapter(resolveBrowserEndpoint());
    void transport.execute({ query, access_token: auth.access_token, variables: {} })
      .then(raw => {
        const result = raw as {data?: {musicAlbums: Album[]}; errors?: unknown[]};
        if (!Array.isArray(result.data?.musicAlbums) || result.errors?.length) throw new Error(t("Music unavailable"));
        if (current) {
          const loaded = result.data.musicAlbums;
          setAlbums(loaded);
          const updated = new Map(loaded.flatMap(item => item.tracks.map(t => [t.id,t] as const)));
          setQueue(existing => existing.map((item,position) => {
            if (position === index && audio.current && !audio.current.error) return item;
            return updated.get(item.id) ?? item;
          }));
        }
      })
      .catch(() => { if (current) setError(t("Your music library could not load.")); });
    return () => { current = false; };
  }, [auth.access_token, retry, opened, visible]);
  function playAlbum(tracks: Track[], start: number) {
    if (!tracks[start]) return;
    if (visible && isPhone()) setExpanded(true);
    if (index === start && track?.id === tracks[start]?.id && audio.current) {
      audio.current.currentTime = 0;
      void audio.current.play().catch(() => setError(t("Press play in the audio controls to continue.")));
    }
    setQueue(tracks); setIndex(start); setError("");
  }
  const homeMusic = homeSlot && albums?.length ? createPortal(<section className="home-albums" aria-label={t("Your music")}><h2>{t("Your music")}</h2>
    {albums.slice(0,3).map(item => <div key={item.id}><MusicArtwork album={item}/><Link to={MUSIC_ROUTE} state={{ music: { section: "Album", album: item.id } satisfies MusicView }}><strong>{item.title}</strong><small>{item.artist}</small></Link>
      {item.tracks.length > 0 && <button aria-label={t("Play album {title}", { title: item.title })} onClick={() => playAlbum(item.tracks,0)}>▶</button>}</div>)}</section>,homeSlot) : null;
  const playingAlbum = track ? albumByTrack.get(track.id) : undefined;
  useMusicMediaSession(audio, track, playingAlbum, index + ":" + track?.id, {
    onPrevious: index > 0 ? () => setIndex(i => Math.max(0, i - 1)) : undefined,
    onNext: index + 1 < queue.length ? () => setIndex(i => Math.min(queue.length - 1, i + 1)) : undefined,
    onStop: stopMusic,
  });
  const allAlbums = albums ?? [];
  const list = section === "Liked songs" ? saved.likes : saved.playlists[activePlaylist] ?? [];
  const rows = section === "Songs" ? [...tracksById.values()]
    : section === "Liked songs" || section === "Playlist" ? list.flatMap(id => tracksById.get(id) ?? [])
    : album?.tracks ?? [];
  const collectionTitle = section === "Playlist" ? activePlaylist : t(SECTION_NAMES[section]);
  const gallery = section === "Home" || section === "Albums" || section === "Artists";
  const artists = [...new Set(allAlbums.map(item => item.artist))].sort((a,b) => a.localeCompare(b));
  const [playing, setPlaying] = useState(false);
  const queuePanel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!queueOpen) return;
    queuePanel.current?.focus();
    const close = (event: KeyboardEvent) => { if (event.key === "Escape") setQueueOpen(false); };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [queueOpen]);

  function startShuffled() {
    const shuffled = [...rows];
    for (let i = shuffled.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]];
    }
    playAlbum(shuffled, 0);
  }
  function albumTiles(items: Album[]) {
    return <div className="studio-albums">{items.map((item, position) =>
      <button key={item.id} data-tv-primary={position === 0 || undefined} onClick={() => chooseAlbum(item)}>
        <MusicArtwork album={item}/><strong>{item.title}</strong><small>{item.artist}</small>
      </button>
    )}</div>;
  }
  const navSections = ["Home", "Artists", "Albums", "Songs", "Liked songs"] as const;
  const playlists = Object.entries(saved.playlists);
  if (!visible && !track) return homeMusic;
  return <section aria-label={t("Music player")} className={visible ? "music-studio" : "studio-floating"}>
    {visible && <>
      <nav className={`studio-nav${libraryOpen ? " open" : ""}`} aria-label={t("Music library")}>
        <button className="studio-library-toggle" aria-expanded={libraryOpen} aria-controls="music-library-choices"
          onClick={() => setLibraryOpen(value => !value)}>{t("Music library")} <span aria-hidden="true">⌄</span></button>
        <div id="music-library-choices">
        <div className="studio-library-links">{navSections.map(name =>
          <button key={name} aria-current={section === name || (section === "Album" && name === "Albums") ? "page" : undefined}
            onClick={() => show({ section: name })}>{t(SECTION_NAMES[name])}</button>
        )}</div>
        <div className="studio-playlists"><h2>{t("Playlists")}</h2>
          {playlists.map(([name, ids]) => <div className="studio-playlist-link" key={name}>
            <button aria-current={section === "Playlist" && activePlaylist === name ? "page" : undefined}
              onClick={() => show({ section: "Playlist", playlist: name })}><i aria-hidden="true"/>{name}</button>
            <button className="studio-mini-play" aria-label={t("Play {name}", { name })} disabled={!ids.some(id => tracksById.has(id))} onClick={() => playSaved(ids)}>▶</button>
          </div>)}
          <button className="studio-new-playlist" onClick={() => setCreating(value => !value)}>{`＋ ${t("New playlist")}`}</button>
        </div>
        {creating && <form className="studio-save open" onSubmit={event => {
          event.preventDefault();
          const name = playlistName.trim();
          if (!name || Object.hasOwn(saved.playlists,name)) return;
          save({...saved, playlists: {...saved.playlists,[name]:queue.map(item => item.id)}});
          setPlaylistName(""); setCreating(false);
        }}>
          <label>{queue.length ? t("Save queue as playlist") : t("Playlist name")}<input ref={playlistInput} maxLength={80} value={playlistName} onChange={e => setPlaylistName(e.target.value)}/></label>
          <button disabled={!playlistName.trim() || Object.hasOwn(saved.playlists,playlistName.trim())}>{t("Save playlist")}</button>
        </form>}</div>
      </nav>

      <section className="music-catalog" aria-label={t("Music collection")}>
        {!albums && !error && <BrowseSkeleton label={t("Loading music")}/>}
        {error && <div role="alert" className="studio-alert">{error} <button onClick={() => setRetry(value => value + 1)}>{t("Retry")}</button></div>}
        {albums && !allAlbums.length && <div className="studio-empty"><MusicArtwork/><div>
          <small>{t("Music library")}</small><h1>{t("Your music library is empty")}</h1><p>{t("Albums appear here after your server scans a music folder.")}</p>
          <button className="primary-button" data-tv-primary onClick={() => setRetry(value => value + 1)}>{t("Refresh music")}</button>
          {auth.viewer?.profile.role === "admin" && !isTelevision(navigator.userAgent) && <a href="/admin/library">{t("Manage libraries")}</a>}
        </div></div>}
        {allAlbums.length > 0 && (gallery ? <>
          <header className="studio-browse-heading"><small>{t("Music library")}</small><h1>{section === "Artists" && artist ? artist : section === "Home" ? t("Your music") : t(SECTION_NAMES[section])}</h1></header>
          {section === "Artists" && !artist ? <div className="studio-artists">{artists.map((name, position) => <button key={name} data-tv-primary={position === 0 || undefined} onClick={() => show({ section: "Artists", artist: name })}>
            <MusicArtwork album={allAlbums.find(item => item.artist === name)}/><strong>{name}</strong></button>)}</div>
            : albumTiles(section === "Artists" ? allAlbums.filter(item => item.artist === artist) : allAlbums)}
        </> : <>
          {album ? <header className="studio-album-head"><MusicArtwork album={album}/><div>
            <small>{t("Album")}</small><h1>{album.title}</h1><p><b>{album.artist}</b><span>{plural(album.tracks.length, "{count} track", "{count} tracks")}</span>
              {album.tracks.some(t => t.durationMs) && <span>{albumLength(album.tracks)}</span>}
              {album.tracks[0]?.format && <code>{album.tracks[0].format}</code>}</p>
            <div className="studio-actions">
              <button className="primary-button" data-tv-primary aria-label={`▶ ${t("Play album")}`} disabled={!rows.length} onClick={() => playAlbum(rows,0)}>{`▶　${t("Play")}`}</button>
              <button className="secondary-button" disabled={rows.length < 2} onClick={startShuffled}>{t("Shuffle")}</button>
              <button className="studio-circle" aria-label={t("Add album to queue")} disabled={!rows.length} onClick={() => setQueue(q => [...q,...rows])}>＋</button>
            </div></div></header> : <header className="studio-browse-heading"><small>{t("Music library")}</small><h1>{collectionTitle}</h1>
              <div className="studio-actions"><button className="primary-button" disabled={!rows.length} onClick={() => playAlbum(rows,0)}>{`▶　${t("Play")}`}</button>
              {section === "Playlist" && <button className="secondary-button" onClick={() => {
                const next = {...saved.playlists}; delete next[activePlaylist]; save({...saved, playlists:next}); navigate(MUSIC_ROUTE, { replace: true, state: { music: { section: "Albums" } satisfies MusicView } });
              }}>{t("Remove playlist")}</button>}</div></header>}
          <div className="studio-track-heading" aria-hidden="true"><span>#</span><span>{t("Title")}</span><span>{t("Time")}</span></div>
          <ol className="studio-tracks" aria-label={section === "Album" ? t("Album tracks") : collectionTitle}>{rows.map((item,position) =>
            <li key={item.id+":"+position} className={track?.id === item.id ? "current" : undefined}>
              <button className="studio-track" aria-current={track?.id === item.id || undefined} onClick={() => playAlbum(rows,position)}>
                <span className="studio-track-number">{track?.id === item.id && playing ? "▥" : position+1}</span>
                <span><strong>{item.title}</strong><small>{item.artist}</small></span>
              </button>
              <button className="studio-like" aria-label={t("Like {title}", { title: item.title })} aria-pressed={saved.likes.includes(item.id)} onClick={() => like(item.id)}>{saved.likes.includes(item.id) ? "♥" : "♡"}</button>
              <button className="studio-enqueue" aria-label={t("Add {title} to queue", { title: item.title })} onClick={() => setQueue(q => [...q,item])}>＋</button>
              <time>{time(item.durationMs)}</time>
            </li>)}</ol>
          {!rows.length && <p className="studio-muted">{section === "Liked songs" ? t("Heart a song to add it here.") : t("No tracks in this collection.")}</p>}
          {album && allAlbums.length > 1 && <section className="studio-more"><h2>{t("More albums")}</h2>{albumTiles(allAlbums.filter(item => item.id !== album.id))}</section>}
        </>)}
      </section>

      <aside className={`studio-queue${queueOpen ? " open" : ""}`} aria-label={t("Up next")} ref={queuePanel} tabIndex={-1}>
        <div className="studio-queue-head"><h2>{t("Up next")}</h2>
          {queue.length > index+1 && <button onClick={() => setQueue(q => q.slice(0,index+1))}>{t("Clear")}</button>}
          <button className="studio-close-queue" onClick={() => setQueueOpen(false)} aria-label={t("Close queue")}>×</button>
        </div>
        {queue.length <= index+1 && <p className="studio-muted">{t("Your queue is empty.")}</p>}
        <ol>{queue.slice(index+1).map((item,i) => <li key={index+1+i}><button onClick={() => setIndex(index+1+i)}>
          <MusicArtwork album={albumByTrack.get(item.id)}/>
          <span><strong>{item.title}</strong><small>{item.artist}</small></span><time>{time(item.durationMs)}</time>
        </button></li>)}</ol>
      </aside>
    </>}
    {homeMusic}
    {track && <audio ref={audio} key={index + ":" + track.id} src={track.streamUrl} autoPlay loop={repeat === "one"}
      onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={advance}
      onError={() => setError(t("This track could not be played. Check the server connection and audio format."))}/>}
    <MusicTransport track={track} album={playingAlbum} audio={audio} visible={visible} expanded={expanded} onExpand={setExpanded} hasQueue={queue.length > 0}
      onPlay={() => setIndex(0)} onPrevious={() => setIndex(i => Math.max(0,i-1))}
      onNext={() => setIndex(i => Math.min(queue.length-1,i+1))} canPrevious={index>0} canNext={index+1<queue.length}
      onShuffle={shuffleUpcoming} canShuffle={queue.length-index>2} repeat={repeat}
      onRepeat={() => setRepeat(repeat === "off" ? "all" : repeat === "all" ? "one" : "off")}
      liked={!!track && saved.likes.includes(track.id)} onLike={() => track && like(track.id)}
      onQueue={() => { setQueueOpen(value => !value); }} onStop={stopMusic}
      onError={setError}/>
  </section>;
}
