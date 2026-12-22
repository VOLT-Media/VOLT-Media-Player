import { msg, plural, t } from "./translate";

export const PASSWORD_MIN_LENGTH = 8;

const BY_CODE: ReadonlyMap<unknown, string> = new Map([
  ["INVALID_USERNAME", msg("Usernames need 1–64 characters and no control characters.")],
  ["USERNAME_TAKEN", msg("That username is already taken.")],
  ["PASSWORD_TOO_SHORT", msg("Passwords need at least {count} characters.")],
  ["PASSWORD_TOO_COMMON", msg("That password is easy to guess. Choose a less common one.")],
]);

// The server gives these no code of their own, so its English words tell them apart.
const BY_WORDS: readonly (readonly [RegExp, string])[] = [
  [/invalid username or password/i, msg("That username and password don't match. Check both and try again.")],
  [/invalid current password/i, msg("That isn't your current password.")],
  [/signed in on as many devices|maximum active sessions/i, msg("This account is signed in on as many devices as it is allowed. Sign out on another device first, or ask the person who runs the server.")],
];

/** What went wrong with a username, a password or signing in, in the shown language. Null for anything else. */
export function accountErrorMessage(code: unknown, message: string): string | null {
  const text = BY_CODE.get(code) ?? BY_WORDS.find(([words]) => words.test(message))?.[1];
  if (text) return t(text, { count: PASSWORD_MIN_LENGTH });
  const wait = /too many (failed sign-in attempts|wrong passwords)\. try again in (?:a|(\d+)) minutes?/i.exec(message);
  if (!wait) return null;
  const minutes = Number(wait[2] ?? 1);
  return /sign-in/i.test(wait[1]!)
    ? plural(minutes, "Too many failed sign-in attempts. Try again in a minute.", "Too many failed sign-in attempts. Try again in {count} minutes.")
    : plural(minutes, "Too many wrong passwords. Try again in a minute.", "Too many wrong passwords. Try again in {count} minutes.");
}
