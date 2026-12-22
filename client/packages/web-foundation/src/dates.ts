import { locale } from "./translate";

/** A moment: milliseconds, which GraphQL may send as text, or an ISO date. */
type Moment = number | string | Date | null | undefined;

const DAY = { day: "numeric", month: "short" } as const;
const DATE = { ...DAY, year: "numeric" } as const;
const formatters = new Map<string, Intl.DateTimeFormat>();

function show(value: Moment, options: Intl.DateTimeFormatOptions, withTime = false): string {
  if (value == null || value === "") return "";
  const date = new Date(typeof value === "string" && /^-?\d+$/.test(value) ? Number(value) : value);
  if (!Number.isFinite(date.getTime())) return "";
  const language = locale();
  const key = JSON.stringify([language, options, withTime]);
  let formatter = formatters.get(key);
  if (!formatter) {
    // "09:05" on a 24-hour clock, "9:05 AM" on a 12-hour one.
    const twelveHours = new Intl.DateTimeFormat(language, { hour: "numeric" }).resolvedOptions().hour12;
    formatter = new Intl.DateTimeFormat(language, withTime ? { ...options, hour: twelveHours ? "numeric" : "2-digit", minute: "2-digit" } : options);
    formatters.set(key, formatter);
  }
  return formatter.format(date);
}

/*
 * One style for every date and time, in the order and clock of the shown language.
 * Each returns "" when there is no valid moment, so callers can say what that means there.
 */

/** "22 Dec 2026" */
export const formatDate = (value: Moment): string => show(value, DATE);
/** "Tue, 22 Dec 2026" */
export const formatWeekday = (value: Moment): string => show(value, { weekday: "short", ...DATE });
/** "22 Dec", where the year is clear, such as under a chart */
export const formatDay = (value: Moment): string => show(value, DAY);
/** "22 Dec 2026, 14:05" */
export const formatDateTime = (value: Moment): string => show(value, DATE, true);
/** "14:05" */
export const formatTime = (value: Moment): string => show(value, {}, true);
