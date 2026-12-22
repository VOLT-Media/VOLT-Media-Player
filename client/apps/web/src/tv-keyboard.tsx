import { t } from "@volt/web-foundation";
import { useRef } from "react";

const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890".split("");

/**
 * An on-screen keyboard for the remote. Focus starts here; Right from the last
 * column moves into results. A hardware keyboard still types into it.
 */
export function TelevisionKeyboard({ value, onChange, label = "Search" }: {
  value: string; onChange: (value: string) => void; label?: string;
}) {
  const grid = useRef<HTMLDivElement>(null);
  const type = (next: string) => onChange(next.slice(0, 256));
  return <div ref={grid} className="tv-keyboard" role="group" aria-label={t("{label} keyboard", { label })}
    onKeyDown={event => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.key.length === 1 && /[\p{L}\p{N} '\-:&.,!?]/u.test(event.key)) { event.preventDefault(); type(value + event.key); return; }
      if (event.key === "Backspace") { event.preventDefault(); type(value.slice(0, -1)); }
    }}>
    <div className="tv-keyboard-keys">
      {LETTERS.map((letter, index) => <button key={letter} type="button" className="tv-key" data-tv-primary={index === 0 ? "" : undefined}
        aria-label={letter} onClick={() => type(value + letter.toLowerCase())}>{letter}</button>)}
    </div>
    <div className="tv-keyboard-actions">
      <button type="button" className="tv-key tv-key-wide" onClick={() => type(value + " ")}>{t("Space")}</button>
      <button type="button" className="tv-key tv-key-wide" aria-disabled={!value} onClick={() => type(value.slice(0, -1))}>{t("Delete")}</button>
      <button type="button" className="tv-key tv-key-wide" aria-disabled={!value} onClick={() => type("")}>{t("Clear")}</button>
    </div>
  </div>;
}
