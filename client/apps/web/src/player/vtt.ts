/** One line of dialogue. `lines` holds plain text with italic, bold and underline runs. */
export type CueRun = { text: string; italic?: boolean; bold?: boolean; underline?: boolean };
export type SubtitleCue = { startMs: number; endMs: number; atTop: boolean; lines: CueRun[][] };

const TIMING = /^((?:\d+:)?\d{1,2}:\d{2}[.,]\d{1,3})\s+-->\s+((?:\d+:)?\d{1,2}:\d{2}[.,]\d{1,3})(.*)$/;
const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", nbsp: "\u00a0", lrm: "\u200e", rlm: "\u200f", quot: "\"", apos: "'", "#39": "'" };

function parseTime(value: string): number {
  const [clock, fraction] = value.replace(",", ".").split(".");
  const seconds = clock.split(":").reduce((total, part) => total * 60 + Number(part), 0);
  return seconds * 1000 + Number(fraction.padEnd(3, "0"));
}

function decode(text: string): string {
  return text.replace(/&(#?\w+);/g, (whole, name: string) => ENTITIES[name.toLowerCase()] ?? whole);
}

/** Keeps i, b and u. Every other tag, and leftover ASS override code, is dropped. */
function parseText(text: string): CueRun[][] {
  const style = { italic: 0, bold: 0, underline: 0 };
  const names = { i: "italic", b: "bold", u: "underline" } as const;
  return text.replace(/\{\\[^}]*\}/g, "").replace(/\\N/g, "\n").split("\n").map(line => {
    const runs: CueRun[] = [];
    for (const part of line.split(/(<[^<>]*>)/)) {
      const tag = /^<(\/?)([a-z]*)[^>]*>$/i.exec(part);
      if (tag) {
        const name = names[tag[2].toLowerCase() as keyof typeof names];
        if (name) style[name] = Math.max(0, style[name] + (tag[1] ? -1 : 1));
      } else if (part) {
        runs.push({
          text: decode(part),
          ...(style.italic ? { italic: true } : {}), ...(style.bold ? { bold: true } : {}), ...(style.underline ? { underline: true } : {}),
        });
      }
    }
    return runs;
  }).filter(runs => runs.some(run => run.text.trim()));
}

/** Reads WebVTT (and the SRT timings some files keep). Broken cues are skipped, not fatal. */
export function parseVtt(source: string): SubtitleCue[] {
  const cues: SubtitleCue[] = [];
  for (const block of source.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n").split(/\n{2,}/)) {
    const lines = block.split("\n");
    const timing = lines.findIndex(line => TIMING.test(line.trim()));
    if (timing < 0 || timing > 1) continue;
    const [, start, end, settings] = TIMING.exec(lines[timing].trim())!;
    const text = lines.slice(timing + 1).join("\n");
    const startMs = parseTime(start), endMs = parseTime(end);
    const parsed = parseText(text);
    if (endMs <= startMs || parsed.length === 0) continue;
    const line = /\bline:(-?\d+(?:\.\d+)?)(%?)/.exec(settings);
    const atTop = /\{\\an[789]\}/.test(text) || (line !== null && !line[1].startsWith("-") && Number(line[1]) < (line[2] ? 40 : 5));
    cues.push({ startMs, endMs, atTop, lines: parsed });
  }
  return cues.sort((a, b) => a.startMs - b.startMs);
}

/** Cues on screen at one moment. Overlapping dialogue stacks in spoken order. */
export function cuesAt(cues: SubtitleCue[], positionMs: number): SubtitleCue[] {
  return cues.filter(cue => cue.startMs <= positionMs && positionMs < cue.endMs);
}
