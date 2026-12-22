import { languageName } from "./player/labels";
import { locale, msg, t, plural } from "@volt/web-foundation";
import { useState, type FormEvent } from "react";

// Searches OpenSubtitles through the server's Jellyfin-compatible routes and
// saves the chosen file next to the video.

export type RemoteSubtitleResult = {
  Id: string;
  Name: string;
  ThreeLetterISOLanguageName: string;
  Format: string;
  DownloadCount?: number | null;
  CommunityRating?: number | null;
  IsHashMatch?: boolean;
  HearingImpaired?: boolean;
  Forced?: boolean;
  AiTranslated?: boolean;
  MachineTranslated?: boolean;
};

export const REMOTE_SUBTITLE_LANGUAGES: Array<[string, string]> = [
  ["eng", "English"], ["spa", "Spanish"], ["fre", "French"], ["ger", "German"], ["ita", "Italian"],
  ["por", "Portuguese"], ["pob", "Portuguese (Brazil)"], ["dut", "Dutch"], ["swe", "Swedish"],
  ["nor", "Norwegian"], ["dan", "Danish"], ["fin", "Finnish"], ["pol", "Polish"], ["cze", "Czech"],
  ["hun", "Hungarian"], ["rum", "Romanian"], ["gre", "Greek"], ["tur", "Turkish"], ["rus", "Russian"],
  ["ukr", "Ukrainian"], ["ara", "Arabic"], ["heb", "Hebrew"], ["hin", "Hindi"], ["chi", "Chinese"],
  ["jpn", "Japanese"], ["kor", "Korean"], ["vie", "Vietnamese"], ["tha", "Thai"], ["ind", "Indonesian"],
];

async function failureMessage(response: Response, fallback: string): Promise<string> {
  if (response.status === 403) return t("Only people who can manage this library can add subtitles.");
  if (response.status === 503) return t("Online subtitle search is not set up on this server. The server owner can add an OpenSubtitles API key (VOLT_OPENSUBTITLES_API_KEY).");
  const text = (await response.text().catch(() => "")).trim();
  return text && text.length < 200 ? `${fallback} ${text}` : fallback;
}

export async function searchRemoteSubtitles(itemId: string, language: string, accessToken: string): Promise<RemoteSubtitleResult[]> {
  const response = await fetch(`/Items/${encodeURIComponent(itemId)}/RemoteSearch/Subtitles/${encodeURIComponent(language)}`, {
    credentials: "same-origin",
    headers: { authorization: `Bearer ${accessToken}` },
  });
  if (!response.ok) throw new Error(await failureMessage(response, t("Subtitle search failed.")));
  return response.json() as Promise<RemoteSubtitleResult[]>;
}

export async function downloadRemoteSubtitle(itemId: string, subtitleId: string, accessToken: string): Promise<void> {
  const response = await fetch(`/Items/${encodeURIComponent(itemId)}/RemoteSearch/Subtitles/${encodeURIComponent(subtitleId)}`, {
    method: "POST",
    credentials: "same-origin",
    headers: { authorization: `Bearer ${accessToken}` },
  });
  if (!response.ok) throw new Error(await failureMessage(response, t("The subtitle could not be added.")));
}

function defaultLanguage(): string {
  const tag = (typeof navigator === "undefined" ? "en" : navigator.language || "en").toLowerCase();
  const byTag: Record<string, string> = { en: "eng", es: "spa", fr: "fre", de: "ger", it: "ita", pt: "por", "pt-br": "pob", nl: "dut", sv: "swe", no: "nor", nb: "nor", da: "dan", fi: "fin", pl: "pol", cs: "cze", hu: "hun", ro: "rum", el: "gre", tr: "tur", ru: "rus", uk: "ukr", ar: "ara", he: "heb", hi: "hin", zh: "chi", ja: "jpn", ko: "kor", vi: "vie", th: "tha", id: "ind" };
  return byTag[tag] ?? byTag[tag.split("-")[0]] ?? "eng";
}

export function RemoteSubtitleSearch({ itemId, accessToken, onAdded }: {
  itemId: string;
  accessToken: string | null;
  onAdded: () => void | Promise<void>;
}) {
  const [language, setLanguage] = useState(defaultLanguage);
  const [results, setResults] = useState<RemoteSubtitleResult[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [added, setAdded] = useState<string | null>(null);

  const search = async (event: FormEvent) => {
    event.preventDefault();
    if (!accessToken) return;
    setBusy("search"); setError(null); setAdded(null);
    try {
      setResults(await searchRemoteSubtitles(itemId, language, accessToken));
    } catch (reason) {
      setResults(null);
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(null);
    }
  };
  const add = async (result: RemoteSubtitleResult) => {
    if (!accessToken) return;
    setBusy(result.Id); setError(null);
    try {
      await downloadRemoteSubtitle(itemId, result.Id, accessToken);
      setAdded(result.Name);
      await onAdded();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(null);
    }
  };

  return (
    <details className="remote-subtitles">
      <summary>{t("Find subtitles online")}</summary>
      <form className="remote-subtitles-form" onSubmit={event => void search(event)}>
        <select aria-label={t("Subtitle language")} value={language} onChange={event => setLanguage(event.currentTarget.value)}>
          {REMOTE_SUBTITLE_LANGUAGES.map(([code, name]) => <option key={code} value={code}>{languageName(code) ?? name}</option>)}
        </select>
        <button className="watch-control-button" type="submit" disabled={busy !== null}>{busy === "search" ? t("Searching…") : t("Search")}</button>
      </form>
      {error ? <p className="watch-settings-error" role="alert">{error}</p> : null}
      {added ? <p className="watch-settings-note" role="status">{t("Added “{added}”. Choose it under Subtitles.", { added })}</p> : null}
      {results && results.length === 0 ? <p className="watch-settings-note">{t("No subtitles found in this language.")}</p> : null}
      {results && results.length > 0 ? (
        <ul className="remote-subtitles-results" aria-label={t("Subtitle search results")}>
          {results.slice(0, 25).map(result => (
            <li key={result.Id}>
              <button type="button" disabled={busy !== null} onClick={() => void add(result)}>
                <span className="remote-subtitles-name">{result.Name}</span>
                <small>
                  {[result.IsHashMatch ? t("Matches this file") : null,
                    result.HearingImpaired ? "SDH" : null,
                    result.Forced ? t("Forced") : null,
                    result.AiTranslated || result.MachineTranslated ? t("Machine translated") : null,
                    result.DownloadCount ? plural(result.DownloadCount, "{number} download", "{number} downloads", { number: result.DownloadCount.toLocaleString(locale()) }) : null,
                  ].filter(Boolean).join(" · ")}
                </small>
                {busy === result.Id ? <small>{t("Adding…")}</small> : null}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </details>
  );
}
