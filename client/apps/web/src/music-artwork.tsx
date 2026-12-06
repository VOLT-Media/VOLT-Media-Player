import { useState, type CSSProperties } from "react";
import type { Album } from "./music-page";

export function MusicArtwork({album}: {album?: Album}) {
  const [failed, setFailed] = useState<string | null>(null);
  const palette = ["#72569b", "#477887", "#467365", "#995f52", "#596592"];
  const seed = Array.from(album?.id ?? "").reduce((value, char) => (value * 31 + char.charCodeAt(0)) >>> 0, 0);
  const image = album?.artworkUrl;
  return <span className="studio-cover" aria-hidden="true"
    style={{"--cover-color": palette[seed % palette.length]} as CSSProperties}>
    {image && failed !== image && <img src={image} alt="" decoding="async" onError={() => setFailed(image)}/>}
  </span>;
}
