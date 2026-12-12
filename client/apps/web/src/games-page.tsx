import { useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { resolveBrowserEndpoint, type AuthSnapshot } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "./runtime/adapters";
import { BrowseArtwork } from "./browse";
import { BrowseSkeleton } from "./loading";
import { isTelevision, isTelevisionBackKey } from "./device";
import "./games.css";

export type Game = {
  id: string; title: string; fileName: string; system: string; systemName: string;
  sizeBytes: number; artworkUrl: string | null; romUrl: string; biosUrl: string | null;
};
const query = "query Games { games { id title fileName system systemName sizeBytes artworkUrl romUrl biosUrl } }";

/** The launcher page that runs the bundled emulator, inside the player's base path. */
export function gameLauncherUrl(game: Game, base = import.meta.env.BASE_URL ?? "/") {
  const hash = new URLSearchParams({ system: game.system, rom: game.romUrl, title: game.title, id: game.id });
  if (game.biosUrl) hash.set("bios", game.biosUrl);
  return `${base.replace(/\/?$/, "/")}play-game.html#${hash}`;
}

export function GamesPage({ auth }: { auth: AuthSnapshot }) {
  const [games, setGames] = useState<Game[] | null>(null);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const [system, setSystem] = useState("all");
  const [search, setSearch] = useSearchParams();
  const playingId = search.get("play");
  const playing = games?.find(game => game.id === playingId) ?? null;

  useEffect(() => {
    let current = true;
    setError("");
    const transport = new BrowserTransportAdapter(resolveBrowserEndpoint());
    void transport.execute({ query, access_token: auth.access_token, variables: {} })
      .then(raw => {
        const result = raw as { data?: { games: Game[] }; errors?: unknown[] };
        if (!Array.isArray(result.data?.games) || result.errors?.length) throw new Error("Games unavailable");
        if (current) setGames(result.data.games);
      })
      .catch(() => { if (current) setError("Your games could not load."); });
    return () => { current = false; };
  }, [auth.access_token, retry]);

  const systems = useMemo(() => {
    const names = new Map<string, string>();
    for (const game of games ?? []) names.set(game.system, game.systemName);
    return [...names].sort((a, b) => a[1].localeCompare(b[1]));
  }, [games]);
  const shown = (games ?? []).filter(game => system === "all" || game.system === system);

  function play(game: Game) { setSearch(previous => { const next = new URLSearchParams(previous); next.set("play", game.id); return next; }); }
  function stop() { setSearch(previous => { const next = new URLSearchParams(previous); next.delete("play"); return next; }, { replace: true }); }

  if (playing) return <GameScreen game={playing} onExit={stop} />;
  if (error) return <section className="games-page"><h1>Games</h1>
    <div className="error-card" role="alert">{error} <button className="text-button" onClick={() => setRetry(value => value + 1)}>Try again</button></div></section>;
  if (!games) return <BrowseSkeleton />;
  if (!games.length) return <section className="games-page"><h1>Games</h1>
    <div className="games-empty"><h2>Your games library is empty</h2>
      <p>Ask the server owner to add a Games library in server settings, then put your own game files in its folder. Sort them into folders named after each console, such as <code>NES</code> or <code>PlayStation</code>. Put BIOS files in a <code>BIOS</code> folder.</p></div></section>;

  return <section className="games-page">
    <div className="games-heading"><h1>Games</h1><span>{games.length} {games.length === 1 ? "game" : "games"}</span></div>
    {systems.length > 1 && <nav className="games-systems" aria-label="Consoles">
      {[["all", "All"] as const, ...systems].map(([id, name]) =>
        <button key={id} className={system === id ? "current" : ""} aria-pressed={system === id} onClick={() => setSystem(id)}>{name}</button>)}
    </nav>}
    <ul className="games-grid">
      {shown.map(game => <li key={game.id}>
        <button className="games-card" onClick={() => play(game)} aria-label={`Play ${game.title} (${game.systemName})`}>
          <BrowseArtwork url={game.artworkUrl} title={game.title} />
          <strong>{game.title}</strong><small>{game.systemName}</small>
        </button>
      </li>)}
    </ul>
  </section>;
}

function GameScreen({ game, onExit }: { game: Game; onExit: () => void }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  const [message, setMessage] = useState("");
  const television = isTelevision(navigator.userAgent);
  useEffect(() => {
    const listen = (event: MessageEvent) => {
      if (event.origin !== window.location.origin || event.source !== frame.current?.contentWindow) return;
      const data = event.data as { type?: string; status?: string; message?: string };
      if (data?.type !== "volt-game") return;
      if (data.status === "ready") setStatus("ready");
      if (data.status === "error") { setStatus("error"); setMessage(data.message ?? "This game can't be opened."); }
    };
    window.addEventListener("message", listen);
    return () => window.removeEventListener("message", listen);
  }, []);
  useEffect(() => {
    // Remote Back leaves the game; inside the game, controllers and keys go to the emulator.
    const back = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !television) return;
      if (event.key === "Escape" || isTelevisionBackKey(event)) { event.preventDefault(); onExit(); }
    };
    window.addEventListener("keydown", back);
    return () => window.removeEventListener("keydown", back);
  }, [onExit, television]);
  return <section className="game-screen" aria-label={`Playing ${game.title}`}>
    <header><button className="secondary-button" onClick={onExit}>← Back to games</button>
      <strong>{game.title}</strong><small>{game.systemName}</small></header>
    {status === "error" && <div className="error-card" role="alert">{message}</div>}
    <iframe ref={frame} title={`${game.title} emulator`} src={gameLauncherUrl(game)}
      allow="fullscreen; gamepad; autoplay" onLoad={() => frame.current?.focus()} />
  </section>;
}
