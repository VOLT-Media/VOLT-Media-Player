import { applyLanguage, formatDate, formatDateTime, formatDay, formatTime, formatWeekday, type Language } from "@volt/web-foundation";
import { afterEach, describe, expect, it, vi } from "vitest";

const moment = new Date(2026, 11, 22, 9, 5);

async function show(language: Language, browser: string) {
  vi.spyOn(navigator, "languages", "get").mockReturnValue([browser]);
  await applyLanguage(language);
}

afterEach(async () => {
  vi.restoreAllMocks();
  await applyLanguage("en");
});

describe("dates and times", () => {
  it.each([
    ["en", "en-GB", "22 Dec 2026, 09:05"],
    ["en", "en-US", "Dec 22, 2026, 9:05 AM"],
    ["de", "de-DE", "22. Dez. 2026, 09:05"],
    ["es", "es-ES", "22 dic 2026, 09:05"],
    ["fr", "fr-FR", "22 déc. 2026, 09:05"],
    ["pt-BR", "pt-BR", "22 de dez. de 2026, 09:05"],
  ] as const)("follow the shown language: %s in %s", async (language, browser, expected) => {
    await show(language, browser);
    expect(formatDateTime(moment).replace(/\s/g, " ")).toBe(expected);
  });

  it("share one style", async () => {
    await show("en", "en-GB");
    expect(formatDate(moment)).toBe("22 Dec 2026");
    expect(formatWeekday(moment)).toBe("Tue, 22 Dec 2026");
    expect(formatDay(moment)).toBe("22 Dec");
    expect(formatTime(moment)).toBe("09:05");
  });

  it("read milliseconds, also as text, and ISO dates", () => {
    const expected = formatDateTime(moment);
    for (const value of [moment.getTime(), String(moment.getTime()), moment.toISOString()]) expect(formatDateTime(value)).toBe(expected);
    expect(formatDateTime(0)).not.toBe("");
  });

  it("are empty without a valid moment", () => {
    for (const value of [null, undefined, "", "broken", NaN]) expect(formatDateTime(value)).toBe("");
  });
});
