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
  return <PageSection title="Trakt" description="People can keep what they watch here up to date on trakt.tv. This is optional.">
    <OwnerOnly reason="The connection to Trakt is shared by everybody on this server, so only its owner sets it up."><TraktSetup /></OwnerOnly>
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
    return result.error ? <EmptyCatalogState title="Trakt settings couldn’t be loaded" body="Check the connection to the server and reload this page." /> : <AdminSkeleton label="Loading Trakt settings…" />;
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
    <Panel title="Status">
      <div className="connection-heading"><StatusChip tone={ready ? "good" : "neutral"}>{ready ? "Ready" : "Not set up"}</StatusChip>
        <span>{ready ? "Everybody can connect their own account in the player, under Settings and then Trakt." : "Enter a Client ID below so that people can connect their accounts."}</span></div>
      {ready && <KeyValueList items={[{ label: "People connected", value: linked }]} />}
    </Panel>
    <Panel title={settings.provided ? "Use your own Trakt app (optional)" : "Connect this server to Trakt"}>
      {settings.provided && <p className="muted-copy">This copy of VOLT already comes with a Client ID, so there is nothing to do here.</p>}
      <ol className="connection-steps">
        <li>Sign in at <a href="https://developer.trakt.tv" target="_blank" rel="noreferrer">developer.trakt.tv</a> and create an app. Choose a name you’ll recognise, such as “Our VOLT server”.</li>
        <li>A new app works for you and up to 16 people you invite on its page there. Invite everybody else who will connect.</li>
        <li>Copy its Client ID and paste it here. VOLT doesn’t need the Client Secret.</li>
      </ol>
      <form onSubmit={submit}><fieldset className="dialog-fields" disabled={change.busy}>
        <label>Client ID<input required value={clientId} maxLength={200} onChange={event => setDraft(event.target.value)} autoComplete="off" autoCapitalize="none" spellCheck={false} /></label>
        {change.error && confirming === null && <div className="error-card" role="alert">{change.error}</div>}
        <div className="connection-actions">
          <button type="submit" className="primary-button" disabled={!clientId.trim() || clientId.trim() === settings.clientId}>{change.busy ? "Checking with Trakt…" : "Save"}</button>
          {settings.clientId && <button type="button" className="secondary-button" onClick={() => { change.setError(null); setConfirming(""); }}>Remove</button>}
        </div>
      </fieldset></form>
    </Panel>
    <Panel title="What is sent">
      <p className="muted-copy">Only for people who connect their own account: the films and episodes they watch, when they watched them, and their ratings. Home videos and titles VOLT couldn’t identify are never sent.</p>
      <p className="muted-copy">VOLT uses Trakt but is not endorsed or certified by Trakt.</p>
    </Panel>
    {confirming !== null && <ConfirmDialog title={confirming ? "Change the Client ID?" : "Remove the Client ID?"}
      confirmLabel={confirming ? "Change" : "Remove"} busyLabel="Saving…"
      body={<p>{linked === 0 ? "Nobody can connect to Trakt until you enter another one." : `${linked === 1 ? "The person who is" : `The ${linked} people who are`} connected will have to connect again. Nothing they watched is lost.`}</p>}
      busy={change.busy} error={change.error} onClose={() => setConfirming(null)} onConfirm={() => void save(confirming)} />}
  </div>;
}
