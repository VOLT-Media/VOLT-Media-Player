import { msg, t } from "@volt/web-foundation";
import { useSyncExternalStore } from "react";

const storageKey = "volt.appearance.v1";
const tints = { lagoon: msg("Lagoon"), amethyst: msg("Amethyst"), amber: msg("Amber") } as const;
type Tint = keyof typeof tints;
type Appearance = { tint: Tint; solid: boolean };

const defaults: Appearance = { tint: "lagoon", solid: false };
let current = defaults;
const listeners = new Set<() => void>();

function decode(raw: string | null): Appearance {
  try {
    const saved = JSON.parse(raw ?? "null");
    return {
      tint: typeof saved?.tint === "string" && Object.prototype.hasOwnProperty.call(tints, saved.tint) ? saved.tint : defaults.tint,
      solid: saved?.solid === true,
    };
  } catch {
    return defaults;
  }
}

function apply(value: Appearance) {
  current = value;
  document.documentElement.dataset.tint = value.tint;
  document.documentElement.dataset.material = value.solid ? "solid" : "glass";
  listeners.forEach(listener => listener());
}

export function initializeAppearance() {
  try {
    apply(decode(window.localStorage.getItem(storageKey)));
  } catch {
    apply(defaults);
  }
  window.addEventListener("storage", event => {
    if (event.key === storageKey || event.key === null) apply(decode(event.newValue));
  });
}

function update(value: Appearance) {
  apply(value);
  try {
    window.localStorage.setItem(storageKey, JSON.stringify(value));
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function AppearanceControls() {
  const appearance = useSyncExternalStore(subscribe, () => current);
  return <div className="appearance-controls">
    <fieldset>
      <legend>{t("Glass tint")}</legend>
      <div className="appearance-tints">
        {(Object.keys(tints) as Tint[]).map(tint =>
          <button key={tint} type="button" className="appearance-tint" data-swatch={tint}
            aria-pressed={appearance.tint === tint} onClick={() => update({ ...appearance, tint })}>
            <span aria-hidden="true"/>{t(tints[tint])}
          </button>
        )}
      </div>
    </fieldset>
    <label className="appearance-solid">
      <input type="checkbox" checked={appearance.solid}
        onChange={event => update({ ...appearance, solid: event.target.checked })}/>
      {t("Reduce transparency")}
    </label>
  </div>;
}
