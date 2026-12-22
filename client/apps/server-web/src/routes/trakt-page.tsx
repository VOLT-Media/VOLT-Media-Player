import { rich } from "@volt/web-ui";
import { plural, t } from "@volt/web-foundation";
import { useState, type FormEvent } from "react";
import { useQuery } from "urql";

import { useAdminMutation } from "../admin-mutation";
import { ConfirmDialog } from "../dialog";
import { useHandleGraphqlError } from "../session";
import { AdminSkeleton, EmptyCatalogState, KeyValueList, PageSection, Panel, StatusChip } from "../ui";
import { OwnerOnly } from "./owner-only";
import "./connections.css";

export const ADMIN_TRAKT_ROUTE = "/admin/trakt";

export type TraktServerSettings = { clientId: string | null; provided: boolean; linkedAccounts: number };

const SETTINGS = "query TraktServerSettings { traktServerSettings }";
const SAVE = "mutation SetTraktClientId($clientId: String!) { setTraktClientId(clientId: $clientId) }";

export function TraktPage() {
  return <PageSection title="Trakt" description={t("People can keep what they watch here up to date on trakt.tv. This is optional.")}>
    <OwnerOnly reason={t("The connection to Trakt is shared by everybody on this server, so only its owner sets it up.")}><TraktSetup /></OwnerOnly>
  </PageSection>;
}

function TraktSetup() {
  const [result, reload] = useQuery<{ traktServerSettings: TraktServerSettings }>({ query: SETTINGS, requestPolicy: "network-only" });
  useHandleGraphqlError(result.error);
  const change = useAdminMutation();
  const [draft, setDraft] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const settings = result.data?.traktServerSettings;
  if (!settings) {
    return result.error ? <EmptyCatalogState title={t("Trakt settings couldn’t be loaded")} body={t("Check the connection to the server and reload this page.")} /> : <AdminSkeleton label={t("Loading Trakt settings…")} />;
  }
  const ready = settings.provided || settings.clientId !== null;
  const clientId = draft ?? settings.clientId ?? "";
  const linked = settings.linkedAccounts;

  async function save(next: string) {
    if (await change.run(SAVE, { clientId: next }, [])) {
      setDraft(null);
      setConfirming(null);
      reload({ requestPolicy: "network-only" });
    }
  }
  function submit(event: FormEvent) {
    event.preventDefault();
    // Links belong to the app that made them, so everybody has to connect again.
    if (linked > 0) { change.setError(null); setConfirming(clientId.trim()); } else void save(clientId.trim());
  }

  return <div className="connections">
    <Panel title={t("Status")}>
      <div className="connection-heading"><StatusChip tone={ready ? "good" : "neutral"}>{ready ? t("Ready") : t("Not set up")}</StatusChip>
        <span>{ready ? t("Everybody can connect their own account in the player, under Settings and then Trakt.") : t("Enter a Client ID below so that people can connect their accounts.")}</span></div>
      {ready && <KeyValueList items={[{ label: t("People connected"), value: linked }]} />}
    </Panel>
    <Panel title={settings.provided ? t("Use your own Trakt app (optional)") : t("Connect this server to Trakt")}>
      {settings.provided && <p className="muted-copy">{t("This copy of VOLT already comes with a Client ID, so there is nothing to do here.")}</p>}
      <ol className="connection-steps">
        <li>{rich("Sign in at <link>developer.trakt.tv</link> and create an app. Choose a name you’ll recognise, such as “Our VOLT server”.", { link: text => <a href="https://developer.trakt.tv" target="_blank" rel="noreferrer">{text}</a> })}</li>
        <li>{t("A new app works for you and up to 16 people you invite on its page there. Invite everybody else who will connect.")}</li>
        <li>{t("Copy its Client ID and paste it here. VOLT doesn’t need the Client Secret.")}</li>
      </ol>
      <form onSubmit={submit}><fieldset className="dialog-fields" disabled={change.busy}>
        <label>{t("Client ID")}<input required value={clientId} maxLength={200} onChange={event => setDraft(event.target.value)} autoComplete="off" autoCapitalize="none" spellCheck={false} /></label>
        {change.error && confirming === null && <div className="error-card" role="alert">{change.error}</div>}
        <div className="connection-actions">
          <button type="submit" className="primary-button" disabled={!clientId.trim() || clientId.trim() === settings.clientId}>{change.busy ? t("Checking with Trakt…") : t("Save")}</button>
          {settings.clientId && <button type="button" className="secondary-button" onClick={() => { change.setError(null); setConfirming(""); }}>{t("Remove")}</button>}
        </div>
      </fieldset></form>
    </Panel>
    <Panel title={t("What is sent")}>
      <p className="muted-copy">{t("Only for people who connect their own account: the films and episodes they watch, when they watched them, and their ratings. Home videos and titles VOLT couldn’t identify are never sent.")}</p>
      <p className="muted-copy">{t("VOLT uses Trakt but is not endorsed or certified by Trakt.")}</p>
    </Panel>
    {confirming !== null && <ConfirmDialog title={confirming ? t("Change the Client ID?") : t("Remove the Client ID?")}
      confirmLabel={confirming ? t("Change") : t("Remove")} busyLabel={t("Saving…")}
      body={<p>{linked === 0 ? t("Nobody can connect to Trakt until you enter another one.") : plural(linked, "The person who is connected will have to connect again. Nothing they watched is lost.", "The {count} people who are connected will have to connect again. Nothing they watched is lost.")}</p>}
      busy={change.busy} error={change.error} onClose={() => setConfirming(null)} onConfirm={() => void save(confirming)} />}
  </div>;
}
