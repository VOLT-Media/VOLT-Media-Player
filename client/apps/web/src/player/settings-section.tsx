import { locale, t } from "@volt/web-foundation";
import { useMemo } from "react";
import type { VoltRuntimeLike } from "../runtime/module";
import { PREFERRED_LANGUAGES, languageKey, languageName } from "./labels";
import { useLanguage } from "@volt/web-ui";
import { SubtitleStyle } from "./panels";
import { usePlayerPreferences, type PlayerPreferences } from "./preferences";
import "./player.css";

function LanguageSelect({ label, unset, value, onChange }: {
  label: string; unset: string; value: string | null; onChange: (language: string | null) => void;
}) {
  const language = useLanguage();
  const current = languageKey(value);
  const languages = useMemo(() => [...new Set([...PREFERRED_LANGUAGES, ...(current ? [current] : [])])]
    .map(code => ({ code, name: languageName(code) ?? code }))
    .sort((left, right) => left.name.localeCompare(right.name, locale())), [current, language]);
  return <label className="settings-row">{label}
    <select value={current ?? ""} onChange={event => onChange(event.currentTarget.value || null)}>
      <option value="">{unset}</option>
      {languages.map(({ code, name }) => <option key={code} value={code}>{name}</option>)}
    </select></label>;
}

/** The player's saved choices, also offered outside a film so they can be set before watching. */
export function PlayerPreferencesSettings({ runtime }: { runtime: VoltRuntimeLike }) {
  const [preferences, update] = usePlayerPreferences(runtime);
  return <div className="settings-group player-settings">
    <LanguageSelect label={t("Audio language")} unset={t("As the file suggests")} value={preferences.audioLanguage}
      onChange={audioLanguage => update({ audioLanguage })} />
    <label className="settings-row">{t("Show subtitles")}
      <select value={preferences.subtitleMode} onChange={event =>
        update({ subtitleMode: event.currentTarget.value as PlayerPreferences["subtitleMode"] })}>
        <option value="off">{t("Only when I turn them on")}</option>
        <option value="foreign">{t("When the audio is in another language")}</option>
        <option value="always">{t("Always")}</option>
      </select></label>
    <LanguageSelect label={t("Subtitle language")} unset={t("Any")} value={preferences.subtitleLanguage}
      onChange={subtitleLanguage => update({ subtitleLanguage })} />
    <label className="settings-row">{t("Skip intros automatically")}
      <input role="switch" type="checkbox" checked={preferences.skipIntros === "always"}
        onChange={event => update({ skipIntros: event.currentTarget.checked ? "always" : "ask" })} /></label>
    <fieldset className="player-settings-look"><legend>{t("Subtitle look")}</legend>
      <SubtitleStyle preferences={preferences} onChange={update} /></fieldset>
  </div>;
}
