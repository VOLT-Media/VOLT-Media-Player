import { Fragment, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import {
  LANGUAGES, applyLanguage, languageChoice, languageSnapshot, loadSavedLanguage, saveLanguage, subscribeToLanguage, t, translated, type LanguageChoice,
} from "@volt/web-foundation";

/** Renders again when the language changes. App calls it, so the pages below need not. */
export const useLanguage = () => useSyncExternalStore(subscribeToLanguage, languageSnapshot);

/** Follows the signed-in person: their language comes with them to every device. */
export function useSavedLanguage(userId: string | null | undefined, accessToken: string | null | undefined) {
  const signedIn = Boolean(userId && accessToken);
  useEffect(() => {
    // Unreachable or older servers leave this device's last language showing.
    if (accessToken) void loadSavedLanguage(accessToken).catch(() => undefined);
  }, [userId, signedIn]);
}

/**
 * Like t(), for a sentence with elements in it. {name} becomes an element, and <name>words</name>
 * hands the translated words to a function:
 * rich("Open {address} or <link>read more</link>", { address: <b>…</b>, link: text => <a href="…">{text}</a> })
 */
export function rich(text: string, values: Record<string, ReactNode | ((text: string) => ReactNode)>): ReactNode {
  const parts: ReactNode[] = [];
  const pattern = /\{(\w+)\}|<(\w+)>(.*?)<\/\2>/g;
  const words = translated(text);
  let end = 0;
  for (let match = pattern.exec(words); match; match = pattern.exec(words)) {
    const value = values[match[1] ?? match[2]];
    parts.push(words.slice(end, match.index), typeof value === "function" ? value(match[3] ?? "") : value ?? match[3] ?? match[0]);
    end = pattern.lastIndex;
  }
  return [...parts, words.slice(end)].map((part, index) => <Fragment key={index}>{part}</Fragment>);
}

/** Changes the words at once, then keeps the choice with the account for other devices. */
export function LanguageControl({ accessToken, className, noteClassName }: {
  accessToken: string | null | undefined; className?: string; noteClassName?: string;
}) {
  useLanguage();
  const [problem, setProblem] = useState<"load" | "save" | null>(null);
  async function choose(next: LanguageChoice) {
    setProblem(null);
    if (!await applyLanguage(next)) { setProblem("load"); return; }
    try { if (accessToken) await saveLanguage(accessToken, next); }
    catch { setProblem("save"); }
  }
  return <>
    <label className={className}>{t("Language")}
      <select value={languageChoice()} onChange={event => void choose(event.currentTarget.value as LanguageChoice)}>
        <option value="">{t("Same as this device")}</option>
        {LANGUAGES.map(({ code, name }) => <option key={code} value={code} lang={code}>{name}</option>)}
      </select></label>
    <p className={noteClassName}>{t("Changes VOLT's menus and messages, not your films. Translations are made by machine, so some wording may be off, and a few messages are still in English.")}</p>
    {problem && <p className={noteClassName} role="alert">{problem === "load"
      ? t("That language could not be loaded. Check your connection and try again.")
      : t("The language changed here, but could not be saved to your account.")}</p>}
  </>;
}
