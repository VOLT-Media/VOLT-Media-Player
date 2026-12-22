import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { currentLanguage, locale, t } from "@volt/web-foundation";
import "./plugin-page.css";

/** What a plugin's page says, as volt-plugin-api/src/view.rs describes it. */
type Tone = "neutral" | "good" | "warning" | "bad";
type Values = Record<string, unknown>;
type PluginLabel = { text: string; tone: Tone };
export type PluginField = {
  name: string; kind: "text" | "long_text" | "secret" | "address" | "choice" | "tick"; label: string; value?: unknown;
  help?: string; placeholder?: string; required: boolean; max_length?: number; choices: Array<{ value: string; label: string }>;
};
export type PluginForm = { title: string; text?: string; fields: PluginField[]; submit: string; danger: boolean; action: string; values?: Values };
export type PluginAction = {
  label: string; description?: string; style: "secondary" | "primary" | "danger";
  open_title?: string; form?: PluginForm; action?: string; values?: Values;
};
export type PluginItem = {
  title: string; subtitle?: string; badge?: PluginLabel; text: string[]; poster: boolean; poster_url?: string; actions: PluginAction[];
};
export type PluginSection = {
  title?: string; text?: string; notice?: PluginLabel; switch?: { label: string; on: boolean; action: string }; items: PluginItem[]; empty?: string;
};
export type PluginView = {
  title: string; intro?: string; search?: { label: string; placeholder: string }; sections: PluginSection[]; refresh_seconds?: number;
};
export type PluginResult = { notice?: string; form?: PluginForm; view?: PluginView };

/** Asks the server one GraphQL question, and throws an Error people can read. */
export type PluginRequest = <T>(query: string, variables: Record<string, unknown>) => Promise<T>;
export type OpenablePluginPage = {
  plugin: string; page: string; where: "player" | "admin"; title: string; searchText: string | null; searchButton: string | null;
};

export const pluginPageRoute = (where: "player" | "admin", plugin: string, page: string) =>
  `/${where}/plugins/${encodeURIComponent(plugin)}/${encodeURIComponent(page)}`;

export const loadPluginPages = async (request: PluginRequest, where: "player" | "admin") =>
  (await request<{ pluginPages: OpenablePluginPage[] }>(
    "query PluginPages($language: String!) { pluginPages(language: $language) }", { language: currentLanguage() },
  )).pluginPages.filter(page => page.where === where);

const LOAD = "query PluginPage($plugin: String!, $page: String!, $language: String!, $query: JSON) { pluginPage(plugin: $plugin, page: $page, language: $language, query: $query) }";
const ACT = `mutation RunPluginAction($plugin: String!, $page: String!, $action: String!, $language: String!, $values: JSON, $query: JSON) {
  runPluginAction(plugin: $plugin, page: $page, action: $action, language: $language, values: $values, query: $query) }`;

const SEARCH_DELAY_MS = 500;
const SHORTEST_REFRESH_S = 5;
/** What an action starts in the background is often done by then. */
const LOOK_AGAIN_MS = 3000;

const reasonOf = (reason: unknown) => reason instanceof Error ? reason.message : t("The server did not answer. Try again.");

/** Plugins write a moment as <time:milliseconds>, because only this device knows its own time zone. */
function words(text: string) {
  return text.replace(/<time:(\d{1,15})>/g, (_, moment) =>
    new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short" }).format(Number(moment)));
}

export type PluginDialogProps = { title: string; busy: boolean; onClose: () => void; children: ReactNode };
export type PluginLinkProps = { to: string; className: string; children: ReactNode; "aria-label"?: string; "data-browse-primary"?: true };

type Props = {
  plugin: string;
  page: string;
  /** What the address says is searched for. */
  search: string;
  onSearch: (text: string) => void;
  request: PluginRequest;
  poster: (url: string | undefined, title: string) => ReactNode;
  dialog: (props: PluginDialogProps) => ReactNode;
  link: (props: PluginLinkProps) => ReactNode;
  /** On a TV, typing happens on this page, which leads back here. */
  searchElsewhere?: string;
  /** The page is read again when this changes. */
  news?: unknown;
};

/** Draws a plugin's page, so that every plugin looks like VOLT and none runs code in the browser. */
export function PluginPage({ plugin, page, search, onSearch, request, poster, dialog, link, searchElsewhere, news }: Props) {
  const [shown, setShown] = useState<{ view: PluginView; search: string } | null>(null);
  const [loadError, setLoadError] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState("");
  const [step, setStep] = useState<{ form: PluginForm; number: number } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const latest = useRef(0);
  const working = useRef(false);
  /** Where the person was when they pressed something that may be gone afterwards. */
  const place = useRef<HTMLElement | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const problem = useRef<HTMLParagraphElement>(null);
  const wanted = search.trim();

  const where = { plugin, page, language: currentLanguage(), query: wanted ? { q: wanted } : {} };

  useEffect(() => {
    const turn = ++latest.current;
    const wait = !shown || shown.search === wanted || searchElsewhere ? 0 : SEARCH_DELAY_MS;
    const timer = window.setTimeout(async () => {
      try {
        const { pluginPage: view } = await request<{ pluginPage: PluginView }>(LOAD, where);
        if (turn === latest.current) { setShown({ view, search: wanted }); setLoadError(""); }
      } catch (reason) { if (turn === latest.current) setLoadError(reasonOf(reason)); }
    }, wait);
    return () => window.clearTimeout(timer);
  }, [request, plugin, page, wanted, news, attempt]);
  useEffect(() => () => { latest.current += 1; }, []);

  const refresh = shown?.view.refresh_seconds;
  useEffect(() => {
    if (!refresh) return;
    const timer = window.setInterval(() => {
      if (!document.hidden && !working.current) setAttempt(value => value + 1);
    }, Math.max(refresh, SHORTEST_REFRESH_S) * 1000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => { if (error && !step) problem.current?.scrollIntoView?.({ block: "nearest" }); }, [error, step]);

  /** A keyboard or remote carries on from here when its button is gone. */
  function keepPlace() {
    window.requestAnimationFrame(() => {
      const focused = document.activeElement;
      if (focused && focused !== document.body && focused.isConnected) return;
      (place.current?.isConnected ? place.current : heading.current)?.focus({ preventScroll: true });
    });
  }

  async function run(name: string, action: string, values: Values, from: HTMLElement | null) {
    if (working.current) return;
    working.current = true;
    if (from) place.current = from;
    const turn = ++latest.current;
    setBusy(name); setError(""); setNotice("");
    try {
      const { runPluginAction: result } = await request<{ runPluginAction: PluginResult }>(ACT, { ...where, action, values });
      setNotice(result.notice ?? "");
      setStep(current => result.form ? { form: result.form, number: (current?.number ?? 0) + 1 } : null);
      if (result.view && turn === latest.current) { setShown({ view: result.view, search: wanted }); setLoadError(""); }
    } catch (reason) { setError(reasonOf(reason)); }
    working.current = false;
    setBusy("");
    keepPlace();
    if (refresh) window.setTimeout(() => { if (!working.current) setAttempt(value => value + 1); }, LOOK_AGAIN_MS);
  }

  if (!shown) return <section className="plugin-page">{loadError
    ? <p className="error-card" role="alert">{loadError} <button type="button" className="text-button" onClick={() => { setLoadError(""); setAttempt(value => value + 1); }}>{t("Try again")}</button></p>
    : <p role="status">{t("Loading…")}</p>}</section>;

  const { view } = shown;
  const searching = shown.search !== wanted && !loadError;
  // A TV remote starts on the first thing to do on the page.
  let first = !(searchElsewhere && view.search && !wanted);
  const seen = new Map<string, number>();
  const keyOf = (text: string) => { const count = seen.get(text) ?? 0; seen.set(text, count + 1); return `${text}#${count}`; };

  function button(action: PluginAction, name: string) {
    const primary = first || undefined;
    first = false;
    const className = action.style === "primary" ? "primary-button" : action.style === "danger" ? "secondary-button secondary-button--danger" : "secondary-button";
    if (action.open_title) return <span key={name}>{link({
      to: `/player/open/${action.open_title}`, className, children: action.label, "aria-label": action.description, "data-browse-primary": primary,
    })}</span>;
    return <button key={name} type="button" className={className} data-browse-primary={primary} aria-label={action.description} aria-busy={busy === name}
      onClick={event => {
        const from = event.currentTarget.closest<HTMLElement>(".plugin-actions");
        if (action.form) { place.current = from; setError(""); setNotice(""); setStep({ form: action.form, number: 0 }); }
        else if (action.action) void run(name, action.action, action.values ?? {}, from);
      }}>{action.label}</button>;
  }

  return <section className="plugin-page">
    <h1 ref={heading} tabIndex={-1}>{view.title}</h1>
    {view.intro ? <p className="plugin-quiet">{words(view.intro)}</p> : null}
    {!view.search ? null : searchElsewhere
      ? link({ to: searchElsewhere, className: wanted ? "secondary-button plugin-find" : "primary-button plugin-find", children: wanted ? t("Search again") : view.search.label, "data-browse-primary": wanted ? undefined : true })
      : <input type="search" className="plugin-search" aria-label={view.search.label} placeholder={view.search.placeholder} value={search} maxLength={200} enterKeyHint="search"
        onChange={event => { setNotice(""); onSearch(event.currentTarget.value); }} />}
    {error && !step ? <p className="error-card" role="alert" ref={problem}>{error}</p> : null}
    {notice ? <p className="plugin-notice" role="status">{words(notice)}</p> : null}
    {loadError ? <p className="error-card" role="alert">{loadError} <button type="button" className="text-button" onClick={() => { setLoadError(""); setAttempt(value => value + 1); }}>{t("Try again")}</button></p> : null}
    {searching ? <p role="status">{t("Searching…")}</p> : null}
    {view.sections.map((section, index) => {
      const sectionKey = keyOf(`section ${section.title ?? index}`);
      return <section key={sectionKey} aria-label={section.title}>
        {section.title ? <h2>{section.title}</h2> : null}
        {section.text ? <p className="plugin-quiet">{words(section.text)}</p> : null}
        {section.notice ? <p className={section.notice.tone === "bad" ? "error-card" : "plugin-notice"} data-tone={section.notice.tone}>{words(section.notice.text)}</p> : null}
        {section.switch ? <label className="settings-row plugin-switch">{section.switch.label}
          <input type="checkbox" role="switch" checked={section.switch.on} aria-busy={busy === sectionKey}
            onChange={event => void run(sectionKey, section.switch!.action, { on: event.currentTarget.checked }, null)} /></label> : null}
        {section.items.length ? <ul>{section.items.map(item => {
          const key = keyOf(`item ${index} ${item.title} ${item.subtitle ?? ""}`);
          return <li key={key} className="plugin-item" aria-label={item.title}>
            {item.poster || item.poster_url ? <span className="plugin-poster" aria-hidden="true">{poster(item.poster_url, item.title)}</span> : null}
            <div className="plugin-words"><strong>{item.title}</strong>
              {item.subtitle ? <small>{words(item.subtitle)}</small> : null}
              {item.badge ? <span className="plugin-badge" data-tone={item.badge.tone}>{words(item.badge.text)}</span> : null}
              {item.text.map((line, number) => <p key={number}>{words(line)}</p>)}</div>
            <div className="plugin-actions" tabIndex={-1}>{item.actions.map((action, number) => button(action, `${key} ${number}`))}</div>
          </li>;
        })}</ul> : section.empty ? <p className="plugin-quiet">{words(section.empty)}</p> : null}
      </section>;
    })}
    {step ? dialog({
      title: step.form.title, busy: !!busy,
      onClose: () => { if (!busy) { setStep(null); setError(""); keepPlace(); } },
      children: <StepForm key={step.number} form={step.form} busy={!!busy} error={error}
        onSubmit={values => void run("form", step.form.action, values, null)} onCancel={() => { setStep(null); setError(""); keepPlace(); }} />,
    }) : null}
  </section>;
}

const startOf = (field: PluginField): unknown =>
  field.kind === "tick" ? field.value === true
    : typeof field.value === "string" ? field.value : field.kind === "choice" ? field.choices[0]?.value ?? "" : "";

function StepForm({ form, busy, error, onSubmit, onCancel }: {
  form: PluginForm; busy: boolean; error: string; onSubmit: (values: Values) => void; onCancel: () => void;
}) {
  const [entered, setEntered] = useState<Values>(() => Object.fromEntries(form.fields.map(field => [field.name, startOf(field)])));
  const id = useId();
  const body = useRef<HTMLFormElement>(null);
  // The next step replaces what had focus.
  useEffect(() => { body.current?.querySelector<HTMLElement>("[data-autofocus]")?.focus(); }, []);
  const first = form.fields[0]?.name;
  const change = (name: string, value: unknown) => setEntered(current => ({ ...current, [name]: value }));
  function submit(event: FormEvent) {
    event.preventDefault();
    event.stopPropagation();
    if (!busy) onSubmit({ ...form.values, ...entered });
  }
  return <form className="plugin-form" ref={body} onSubmit={submit}>
    {form.text ? <p>{words(form.text)}</p> : null}
    {form.fields.map(field => {
      const help = field.help ? `${id}-${field.name}` : undefined;
      const shared = { required: field.required, "aria-describedby": help, "data-autofocus": field.name === first || undefined };
      const typed = {
        ...shared, value: String(entered[field.name]), maxLength: field.max_length, placeholder: field.placeholder,
        onChange: (event: { currentTarget: { value: string } }) => change(field.name, event.currentTarget.value),
      };
      return <div key={field.name} className="plugin-field">
        {field.kind === "tick"
          ? <label className="plugin-tick"><input type="checkbox" {...shared} checked={entered[field.name] === true} onChange={event => change(field.name, event.currentTarget.checked)} />{field.label}</label>
          : <label><span>{field.label}</span>{field.kind === "long_text" ? <textarea rows={3} {...typed} />
            : field.kind === "choice" ? <select {...shared} value={typed.value} onChange={typed.onChange}>
              {field.choices.map(choice => <option key={choice.value} value={choice.value}>{choice.label}</option>)}</select>
              : field.kind === "address" ? <input type="text" inputMode="url" autoCapitalize="none" autoComplete="off" spellCheck={false} {...typed} />
                : field.kind === "secret" ? <input type="password" autoComplete="new-password" {...typed} />
                  : <input type="text" autoComplete="off" {...typed} />}</label>}
        {help ? <p id={help} className="plugin-quiet">{field.help}</p> : null}
      </div>;
    })}
    {error ? <p className="error-card" role="alert">{error}</p> : null}
    <div className="plugin-form-actions">
      <button type="button" className="secondary-button" data-autofocus={!first || undefined} disabled={busy} onClick={onCancel}>{t("Cancel")}</button>
      <button type="submit" className={form.danger ? "secondary-button secondary-button--danger" : "primary-button"} aria-busy={busy}>{busy ? t("One moment…") : form.submit}</button>
    </div>
  </form>;
}
