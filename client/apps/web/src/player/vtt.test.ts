import { describe, expect, it } from "vitest";
import { cuesAt, parseVtt } from "./vtt";

const words = (source: string) => parseVtt(source).map(cue => cue.lines.map(line => line.map(run => run.text).join("")).join("/"));

describe("reading subtitles", () => {
  it("reads timings with and without hours, identifiers and Windows line endings", () => {
    const cues = parseVtt("\uFEFFWEBVTT\r\n\r\nintro\r\n00:01.500 --> 00:02.000\r\nHello\r\n\r\n01:00:00.000 --> 01:00:01.000 align:start\r\nLater");
    expect(cues.map(cue => [cue.startMs, cue.endMs])).toEqual([[1_500, 2_000], [3_600_000, 3_601_000]]);
  });

  it("skips notes, empty cues and cues that end before they start", () => {
    expect(words("WEBVTT\n\nNOTE 00:00.000\n\n00:03.000 --> 00:01.000\nBackwards\n\n00:04.000 --> 00:05.000\n \n\n00:06.000 --> 00:07.000\nKept")).toEqual(["Kept"]);
  });

  it("keeps emphasis across lines, decodes entities and drops other markup", () => {
    const [cue] = parseVtt("WEBVTT\n\n00:01.000 --> 00:02.000\n<i>One\ntwo</i> <v Anna>&lt;three&gt; &amp; <c.yellow>four</c>");
    expect(cue.lines).toEqual([
      [{ text: "One", italic: true }],
      [{ text: "two", italic: true }, { text: " " }, { text: "<three> & " }, { text: "four" }],
    ]);
    expect(words("WEBVTT\n\n00:01.000 --> 00:02.000\n<script>alert(1)</script>")).toEqual(["alert(1)"]);
  });

  it("places signs at the top when the file asks for it", () => {
    const cues = parseVtt("WEBVTT\n\n00:01.000 --> 00:02.000 line:5%\nSign\n\n00:02.000 --> 00:03.000 line:90%\nLow\n\n00:03.000 --> 00:04.000\n{\\an8}Styled\n\n00:04.000 --> 00:05.000 line:-1\nLast row");
    expect(cues.map(cue => cue.atTop)).toEqual([true, false, true, false]);
    expect(cues[2].lines[0][0].text).toBe("Styled");
  });

  it("shows overlapping lines together and ends each on time", () => {
    const cues = parseVtt("WEBVTT\n\n00:02.000 --> 00:04.000\nSecond\n\n00:01.000 --> 00:03.000\nFirst");
    expect(cuesAt(cues, 2_500).map(cue => cue.lines[0][0].text)).toEqual(["First", "Second"]);
    expect(cuesAt(cues, 3_000)).toHaveLength(1);
    expect(cuesAt(cues, 4_000)).toHaveLength(0);
  });
});
