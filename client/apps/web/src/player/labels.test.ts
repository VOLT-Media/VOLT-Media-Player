import { describe, expect, it } from "vitest";
import { administratorStop, mediaInfoRows } from "./labels";

describe("administratorStop", () => {
  it.each([
    ["Stopped by the server administrator.", "Stopped by the server administrator.", null],
    ["Error: Stopped by the server administrator: Bedtime: now", "Stopped by the server administrator: Bedtime: now", "Bedtime: now"],
  ])("reads %s", (message, reason, note) => expect(administratorStop(message)).toEqual({ reason, note }));

  it.each(["playback session has already ended", "Stopped by the server", "", null])("ignores %s", message =>
    expect(administratorStop(message)).toBeNull());
});

describe("mediaInfoRows", () => {
  it("names the video, each audio track and the subtitles", () => {
    expect(mediaInfoRows({
      width: 3840, height: 1600, videoCodec: "hevc", videoBitDepth: 10, frameRate: 23.976023, bitrateBps: 24_500_000,
      audio: [
        { language: "eng", codec: "truehd", profile: "Dolby TrueHD + Dolby Atmos", channels: 8 },
        { language: "fre", codec: "ac3", channels: 6 }, { language: "fre", codec: "ac3", channels: 6 },
        { language: null, codec: "dts", profile: "DTS-HD MA", channels: 6, title: "Commentary" },
      ],
      subtitles: [{ language: "eng", isForced: false, isSdh: true }, { language: "spa", isForced: true, isSdh: false }],
    })).toEqual([
      { label: "Video", values: ["3840 × 1600 · HEVC (H.265) · 10-bit · 23.976 fps · 24.5 Mbps"] },
      { label: "Audio", values: ["English · Dolby Atmos · 7.1 surround", "French · Dolby Digital · 5.1 surround", "Commentary · DTS-HD MA · 5.1 surround"] },
      { label: "Subtitles", values: ["English (SDH), Spanish (forced)"] },
    ]);
  });

  it("leaves out what the server could not read", () => {
    expect(mediaInfoRows({ audio: [], subtitles: [] })).toEqual([]);
  });
});
