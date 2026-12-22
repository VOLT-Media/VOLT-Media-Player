import { locale, plural, t } from "@volt/web-foundation";
import { DvrSettings, SETTINGS_FIELDS, type DvrConfig } from "./dvr-settings";
import { useEffect, useRef, useState } from "react";
import type { AuthSnapshot } from "@volt/web-foundation";
import { useSessionClient } from "../session";
import { expectGraphqlResult } from "../graphql";
import { AdminSkeleton, PageSection } from "../ui";
import { isAdmin } from "../permissions";
import { KodiRepositories } from "./kodi-repositories";
export type TunerSettings = {
  dvr?:DvrConfig;
  enabled: boolean;
  freeProvider: string;
  sources: Array<{
    id: string;
    name: string;
    kind: string;
    channelCount: number;
    tunerCount: number;
    refreshedAt: number;
    guideMessage?: string | null;
  }>;
};
export const LIVE_SETTINGS = `query{liveTvConfiguration${SETTINGS_FIELDS}}`;
export const LIVE_CONFIGURE =
  `mutation($enabled:Boolean!,$freeProvider:String!){saveLiveTvConfiguration(enabled:$enabled,freeProvider:$freeProvider)${SETTINGS_FIELDS}}`;
export const LIVE_ADD =
  `mutation($name:String!,$kind:String!,$url:String!,$guideUrl:String,$deviceGuide:Boolean!,$simultaneous:Int=1){connectLiveTvSource(name:$name,kind:$kind,url:$url,guideUrl:$guideUrl,deviceGuide:$deviceGuide,simultaneous:$simultaneous)${SETTINGS_FIELDS}}`;
export function TvGuidePage({ auth, addonsOnly = false }: { auth: AuthSnapshot; addonsOnly?: boolean }) {
  const client = useSessionClient();
  const [settings, setSettings] = useState<TunerSettings | null>(null),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false),
    [adding, setAdding] = useState(false),
    [retry, setRetry] = useState(0);
  const allowed = isAdmin(auth);
  useEffect(() => {
    if (!allowed) return;
    let active = true;
    void expectGraphqlResult<
      { liveTvConfiguration: TunerSettings },
      Record<string, never>
    >(
      client
        .query(LIVE_SETTINGS, {}, { requestPolicy: "network-only" })
        .toPromise(),
    )
      .then((d) => {
        if (active) {
          setSettings(d.liveTvConfiguration);
          setError("");
        }
      })
      .catch((e) => {
        if (active) setError(e.message);
      });
    return () => {
      active = false;
    };
  }, [client, retry, allowed]);
  async function mutate(query: string, variables: Record<string, unknown>) {
    setBusy(true);
    setError("");
    try {
      const data = await expectGraphqlResult<
        Record<string, TunerSettings>,
        Record<string, unknown>
      >(client.mutation(query, variables).toPromise());
      setSettings(Object.values(data)[0]);
      return true;
    } catch (e) {
      setError(
        e instanceof Error ? e.message : t("The setting could not be saved."),
      );
      return false;
    } finally {
      setBusy(false);
    }
  }
  if (!isAdmin(auth))
    return (
      <PageSection
        title={t("TV Guide")}
        description={t("An administrator can set up Live TV.")}
      >
        <p>{t("Ask your server owner to manage tuners.")}</p>
      </PageSection>
    );
  if (addonsOnly) return <PageSection title={t("Kodi add-ons")} description={t("Manage video add-ons and their repositories on this server.")}>
    {error && <p role="alert">{error} <button onClick={() => setRetry(value => value + 1)}>{t("Retry")}</button></p>}
    {!settings && !error && <p role="status">{t("Loading add-ons…")}</p>}
    {settings && <>              {!settings.sources.some(s => s.kind === "kodi") && <section className="tv-settings-card">
                <h2>{t("Kodi plug-ins")}</h2>
                <p>{t("Run compatible Python video add-ons on this Volt server.")}</p>
                <button className="secondary-button" disabled={busy} onClick={() => void mutate(LIVE_ADD,
                  {name:t("Video add-ons"), kind:"kodi", url:"", guideUrl:null, deviceGuide:false})}>{t("Enable plug-in hosting")}</button>
              </section>}
              {settings.sources.filter(s => s.kind === "kodi").map(s =>
                <KodiRepositories key={s.id} sourceId={s.id} name={s.name}/>)}
</>}
  </PageSection>;
  return (
    <PageSection
      title={t("Live TV & DVR")}
      description={t("Tuners, guide data and recordings.")}
    >
      {error && (
        <div className="error-card" role="alert">
          {error}
          <button
            className="text-button"
            onClick={() => setRetry((v) => v + 1)}
          >
            {t("Try again")}
          </button>
        </div>
      )}
      {!settings && !error && (
        <AdminSkeleton label={t("Loading TV Guide settings")} />
      )}
      {settings && (
        <div className="tv-settings-stack">
          <section className="tv-settings-card">
            <div className="tv-settings-heading">
              <div>
                <h2>{t("Live TV")}</h2>
                <p>
                  {t("Show Live TV in navigation and allow adult profiles to watch your channels.")}
                </p>
              </div>
              <label className="tv-enable">
                <input
                  type="checkbox"
                  checked={settings.enabled}
                  disabled={busy}
                  onChange={(e) =>
                    void mutate(LIVE_CONFIGURE, {
                      enabled: e.target.checked,
                      freeProvider: settings.freeProvider,
                    })
                  }
                />
                {t("Enable Live TV")}
              </label>
            </div>
            {!settings.enabled && (
              <p className="field-help">
                {t("Off by default. Your tuner settings are kept when this is switched off.")}
              </p>
            )}
          </section>
          {settings.enabled && (
            <>
              <section className="tv-settings-card tv-manage-providers">
                <h2>{t("Free TV services")}</h2>
                <p>
                  {t("These services open in their official app or website, where their channels and guide are available.")}
                </p>
                <label>
                  {t("Service")}
                  <select
                    value={settings.freeProvider}
                    disabled={busy}
                    onChange={(e) =>
                      void mutate(LIVE_CONFIGURE, {
                        enabled: true,
                        freeProvider: e.target.value,
                      })
                    }
                  >
                    <option value="">{t("None")}</option>
                    <option value="pluto">{t("Pluto TV — official service")}</option>
                    <option value="plex">
                      {t("Plex Live TV — official service")}
                    </option>
                  </select>
                </label>
                <p className="field-help">
                  {t("Volt does not import, remove ads from, or restream these providers’ channels.")}
                </p>
              </section>
              <section className="tv-settings-card tv-manage-tuners">
                <div className="tv-settings-heading">
                  <div>
                    <h2>{t("Your tuners")}</h2>
                    <p>
                      {t("Watch channels from your antenna or an authorised network tuner inside Volt.")}
                    </p>
                  </div>
                  <button
                    className="primary-button"
                    disabled={busy}
                    onClick={() => setAdding(true)}
                  >
                    {t("Add tuner")}
                  </button>
                </div>
                {settings.sources.length === 0 ? (
                  <p className="muted-copy">
                    {t("No tuners yet. Add an HDHomeRun or a network tuner with an M3U channel list.")}
                  </p>
                ) : (
                  <div className="tv-tuners">
                    {settings.sources.map((s) => (
                      <article key={s.id}>
                        <div>
                          <strong>{s.name}</strong>
                          <p>
                            {[
                              s.kind === "hdhomerun" ? "HDHomeRun" : s.kind === "kodi" ? t("Kodi add-ons") : t("Network tuner"),
                              s.kind === "kodi" ? t("Hosted by Volt") : plural(s.channelCount, "{count} channel", "{count} channels"),
                              plural(s.tunerCount, "{count} simultaneous stream", "{count} simultaneous streams"),
                            ].join(" · ")}
                          </p>
                          <small>
                            {t("Updated {date}", { date: new Date(s.refreshedAt).toLocaleString(locale()) })}
                          </small>
                          {s.guideMessage && (
                            <p role="status">{s.guideMessage}</p>
                          )}
                        </div>
                        <button
                          className="secondary-button"
                          disabled={busy}
                          onClick={() =>
                            void mutate(
                              `mutation($id:String!){disconnectLiveTvSource(sourceId:$id)${SETTINGS_FIELDS}}`,
                              { id: s.id },
                            )
                          }
                          aria-label={t("Remove {name}", { name: s.name })}
                        >
                          {t("Remove")}
                        </button>
                      </article>
                    ))}
                  </div>
                )}
                {settings.sources.length > 0 && (
                  <button
                    className="secondary-button"
                    disabled={busy}
                    onClick={() => void mutate(`mutation{refreshLiveTvSources${SETTINGS_FIELDS}}`, {})}
                  >
                    {busy ? t("Updating…") : t("Refresh channels & guide")}
                  </button>
                )}
                <p className="field-help">
                  {t("Guide data refreshes automatically. Protected channels are excluded. Channel lists can use MPEG-TS or HLS streams; USB tuners need a network bridge such as TVHeadend.")}
                </p>
              </section>
              {settings.dvr && <DvrSettings config={settings.dvr} onSave={setSettings}/>}
              <a className="secondary-button" href="/admin/kodi">{t("Manage Kodi add-ons")}</a>
            </>
          )}
        </div>
      )}
      {adding && (
        <AddTunerDialog
          onClose={() => setAdding(false)}
          onAdd={async (values) => {
            const data = await expectGraphqlResult<
              { connectLiveTvSource: TunerSettings },
              Record<string, unknown>
            >(client.mutation(LIVE_ADD, values).toPromise());
            setSettings(data.connectLiveTvSource);
          }}
        />
      )}
    </PageSection>
  );
}
export function AddTunerDialog({
  onClose,
  onAdd,
}: {
  onClose: () => void;
  onAdd: (value: Record<string, unknown>) => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [kind, setKind] = useState("hdhomerun"),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    return () => previous?.focus();
  }, []);
  return (
    <dialog
      ref={dialog}
      className="library-dialog"
      aria-labelledby="add-tuner-title"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
    >
      <div className="dialog-heading">
        <span className="dialog-kicker">{t("Live TV")}</span>
        <button
          className="icon-button"
          aria-label={t("Close add tuner")}
          disabled={busy}
          onClick={onClose}
        >
          ×
        </button>
      </div>
      <h2 id="add-tuner-title">{t("Add a tuner")}</h2>
      <p className="muted-copy">
        {t("Connect a tuner you own or a stream source you are authorised to use.")}
      </p>
      <form
        className="stack"
        onSubmit={async (e) => {
          e.preventDefault();
          const values = new FormData(e.currentTarget);
          setBusy(true);
          setError("");
          try {
            await onAdd({
              kind,
              name: values.get("name"),
              url: values.get("url") || "",
              guideUrl: values.get("guideUrl") || null,
              deviceGuide:
                kind === "hdhomerun" && values.get("deviceGuide") === "on",
              ...(kind === "m3u"
                ? { simultaneous: Number(values.get("simultaneous")) || 1 }
                : {}),
            });
            onClose();
          } catch (err) {
            setError(
              err instanceof Error
                ? err.message
                : t("Could not connect to the tuner."),
            );
          } finally {
            setBusy(false);
          }
        }}
      >
        <fieldset className="dialog-fields" disabled={busy}>
          <label>
            {t("Tuner type")}
            <select value={kind} onChange={(e) => setKind(e.target.value)}>
              <option value="hdhomerun">HDHomeRun</option>
              <option value="m3u">{t("Other network tuner (M3U)")}</option>
              <option value="kodi">{t("Kodi video add-ons")}</option>
            </select>
          </label>
          <label>
            {t("Name")}
            <input
              name="name"
              required
              maxLength={100}
              placeholder={t("Living room tuner")}
              autoFocus
            />
          </label>
          {kind !== "kodi" && <label>
            {kind === "hdhomerun"
              ? t("Tuner address")
              : t("M3U channel-list address")}
            <input
              key={kind}
              name="url"
              required
              placeholder={
                kind === "hdhomerun"
                  ? "192.168.1.100"
                  : "http://tuner:9981/playlist/channels"
              }
              maxLength={2048}
            />
          </label>}
          {kind !== "kodi" && <label>
            {t("XMLTV guide address (optional)")}
            <input
              name="guideUrl"
              type="url"
              placeholder="https://your-guide.example/guide.xml"
              maxLength={2048}
            />
          </label>}
          {kind === "hdhomerun" && (
            <label className="toggle-row">
              <input name="deviceGuide" type="checkbox" defaultChecked />
              <span>{t("Use the HDHomeRun guide service when no XMLTV address is provided")}</span>
            </label>
          )}
          {kind === "m3u" && (
            <label>
              {t("Streams at the same time")}
              <input
                name="simultaneous"
                type="number"
                min={1}
                max={16}
                defaultValue={1}
                required
              />
              <span className="field-help">
                {t("How many people and recordings may use this list at once. Check your provider’s limit before raising it.")}
              </span>
            </label>
          )}
        </fieldset>
        {error && (
          <p className="error-card" role="alert">
            {error}
          </p>
        )}
        <div className="dialog-actions">
          <button
            className="secondary-button"
            type="button"
            disabled={busy}
            onClick={onClose}
          >
            {t("Cancel")}
          </button>
          <button className="primary-button" disabled={busy}>
            {busy ? t("Connecting…") : t("Connect & find channels")}
          </button>
        </div>
      </form>
    </dialog>
  );
}

