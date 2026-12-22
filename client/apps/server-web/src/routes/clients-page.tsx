import { AdminSkeleton } from "../ui";
import { useState, type FormEvent } from "react";
import { useQuery, type AnyVariables } from "urql";

import { browserDeviceId, type AuthSnapshot, locale, t } from "@volt/web-foundation";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import { isAdmin } from "../permissions";
import { useHandleGraphqlError, useSessionClient } from "../session";
import { EmptyCatalogState, PageSection, Panel, StatusChip } from "../ui";

export const ADMIN_CLIENTS_ROUTE = "/admin/clients";

export const CLIENTS_QUERY = `
  query LoadClients {
    clients {
      id
      clientDeviceId
      name
      platform
      state
      pairingCode
      requestedAt
      decidedAt
      lastSeenAt
      remoteAddress
      decidedBy {
        id
        username
        displayName
      }
    }
  }
`;

export const ACCESS_POLICY_QUERY = `
  query LoadServerAccessPolicy {
    serverAccessPolicy {
      accountCreationAllowed
      trustLoopbackClients
    }
  }
`;

type ClientState = "PENDING" | "APPROVED" | "DENIED" | "REVOKED";

export type ClientRecord = {
  id: string;
  clientDeviceId: string;
  name: string;
  platform: string;
  state: ClientState;
  pairingCode: string | null;
  requestedAt: string;
  decidedAt: string | null;
  lastSeenAt: string | null;
  remoteAddress: string | null;
  decidedBy: { id: string; username: string; displayName: string } | null;
};

type AccessPolicy = {
  accountCreationAllowed: boolean;
  trustLoopbackClients: boolean;
};

function formatDateTime(value: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isFinite(date.getTime()) ? date.toLocaleString(locale()) : "—";
}

function clientLabel(client: ClientRecord): string {
  return `${client.name} (${client.platform})`;
}

export function ClientsPage({ auth }: { auth: AuthSnapshot }) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [confirmRevokeId, setConfirmRevokeId] = useState<string | null>(null);
  const [pairingCode, setPairingCode] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const owner = isAdmin(auth);
  const [thisDevice] = useState(() => browserDeviceId());
  const [confirmDisableTrust, setConfirmDisableTrust] = useState(false);

  const [clientsResult, reexecuteClients] = useQuery<{ clients: ClientRecord[] }>({
    query: CLIENTS_QUERY,
    requestPolicy: "network-only",
  });
  const [policyResult, reexecutePolicy] = useQuery<{ serverAccessPolicy: AccessPolicy }>({
    query: ACCESS_POLICY_QUERY,
    requestPolicy: "network-only",
  });

  useHandleGraphqlError(clientsResult.error, policyResult.error);
  useReexecuteOnInvalidation(["identity"], reexecuteClients);
  useReexecuteOnInvalidation(["identity"], reexecutePolicy);

  const clients = clientsResult.data?.clients ?? [];
  const pending = clients.filter((entry) => entry.state === "PENDING");
  const approved = clients.filter((entry) => entry.state === "APPROVED");
  const rejected = clients.filter(
    (entry) => entry.state === "DENIED" || entry.state === "REVOKED",
  );
  const policy = policyResult.data?.serverAccessPolicy ?? null;

  const runMutation = async <TData, TVariables extends AnyVariables>(
    key: string,
    query: string,
    variables: TVariables,
  ): Promise<TData | null> => {
    if (busy[key]) return null;
    setBusy((current) => ({ ...current, [key]: true }));
    setLocalError(null);
    setNotice(null);
    try {
      const data = await expectGraphqlResult<TData, TVariables>(
        client.mutation(query, variables).toPromise(),
      );
      invalidate(["identity", "sessions", "audit"]);
      return data;
    } catch (error) {
      setLocalError(graphqlErrorMessage(error as Error));
      return null;
    } finally {
      setBusy((current) => ({ ...current, [key]: false }));
    }
  };

  const approve = (entry: ClientRecord) =>
    runMutation(
      entry.id,
      `
        mutation ApproveClient($id: ID) {
          approveClient(id: $id) { id state }
        }
      `,
      { id: entry.id },
    );

  const deny = (entry: ClientRecord) =>
    runMutation(
      entry.id,
      `
        mutation DenyClient($id: ID!) {
          denyClient(id: $id) { id state }
        }
      `,
      { id: entry.id },
    );

  const revoke = async (entry: ClientRecord) => {
    setConfirmRevokeId(null);
    await runMutation(
      entry.id,
      `
        mutation RevokeClient($id: ID!) {
          revokeClient(id: $id) { id state }
        }
      `,
      { id: entry.id },
    );
  };

  const approveByCode = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const code = pairingCode.trim();
    if (!code) return;
    const data = await runMutation<
      { approveClient: { id: string; name: string } },
      { pairingCode: string }
    >(
      "pairing-code",
      `
        mutation ApproveClientByCode($pairingCode: String) {
          approveClient(pairingCode: $pairingCode) { id name }
        }
      `,
      { pairingCode: code },
    );
    if (data) {
      setPairingCode("");
      setNotice(t("Approved {name}.", { name: data.approveClient.name }));
    }
  };

  const setPolicy = (input: Partial<AccessPolicy>) =>
    runMutation(
      "policy",
      `
        mutation SetServerAccessPolicy($input: ServerAccessPolicyInput!) {
          setServerAccessPolicy(input: $input) { id accountCreationAllowed }
        }
      `,
      { input },
    );

  return (
    <PageSection
      title={t("Devices")}
      description={t("Approve devices and manage access to your server.")}
    >
      {localError ? <div className="error-card" role="alert">{localError}</div> : null}
      {notice ? <div className="notice-card" role="status">{notice}</div> : null}
      {[clientsResult.error, policyResult.error].filter(Boolean).map((error, index) => (
        <div className="error-card" role="alert" key={index}>{error!.message}</div>
      ))}

      <div className="panel-grid panel-grid--clients">
        <Panel title={t("Waiting for approval")}>
          <form className="pairing-code-form" onSubmit={approveByCode}>
            <label htmlFor="pairing-code-input">{t("Pairing code")}</label>
            <div className="password-inline">
              <input
                id="pairing-code-input"
                autoComplete="off"
                autoCapitalize="characters"
                placeholder="K7P-4QX"
                spellCheck={false}
                value={pairingCode}
                onChange={(event) => setPairingCode(event.target.value)}
              />
              <button
                className="primary-button"
                disabled={!pairingCode.trim() || !!busy["pairing-code"]}
                type="submit"
              >
                {t("Approve code")}
              </button>
            </div>
          </form>
          {clientsResult.fetching && !clientsResult.data ? (
            <AdminSkeleton label={t("Loading clients…")} />
          ) : pending.length === 0 ? (
            <EmptyCatalogState
              title={t("No pending requests")}
              body={t("New apps and browsers appear here with the code they show while they wait.")}
            />
          ) : (
            <div className="table-shell">
              <table className="responsive-table pending-device-cards" role="table" aria-label={t("Pending clients")}>
                <thead role="rowgroup">
                  <tr role="row">
                    <th role="columnheader" scope="col">{t("Client")}</th>
                    <th role="columnheader" scope="col">{t("Code")}</th>
                    <th role="columnheader" scope="col">{t("Address")}</th>
                    <th role="columnheader" scope="col">{t("Requested")}</th>
                    <th role="columnheader" scope="col">{t("Decision")}</th>
                  </tr>
                </thead>
                <tbody role="rowgroup">
                  {pending.map((entry) => (
                    <tr role="row" key={entry.id}>
                      <td role="cell" data-label={t("Client")}>
                        <div className="table-stack">
                          <strong>{entry.name}</strong>
                          <span>{entry.platform}</span>
                        </div>
                      </td>
                      <td role="cell" data-label={t("Code")}>
                        <span className="pairing-code pairing-code--inline">
                          {entry.pairingCode ?? "—"}
                        </span>
                      </td>
                      <td role="cell" data-label={t("Address")}>{entry.remoteAddress ?? "—"}</td>
                      <td role="cell" data-label={t("Requested")}>{formatDateTime(entry.requestedAt)}</td>
                      <td role="cell" data-label={t("Decision")}>
                        <div className="row-actions">
                          <button
                            className="primary-button"
                            disabled={!!busy[entry.id]}
                            aria-label={t("Approve {client}", { client: clientLabel(entry) })}
                            onClick={() => void approve(entry)}
                            type="button"
                          >
                            {t("Approve")}
                          </button>
                          <button
                            className="secondary-button"
                            disabled={!!busy[entry.id]}
                            aria-label={t("Deny {client}", { client: clientLabel(entry) })}
                            onClick={() => void deny(entry)}
                            type="button"
                          >
                            {t("Deny")}
                          </button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>

        <Panel title={t("Server access")}>
          {policy ? (
            <div className="stack access-policy">
              <label className="toggle-row">
                <input
                  type="checkbox" role="switch"
                  checked={policy.accountCreationAllowed}
                  disabled={!owner || !!busy.policy}
                  onChange={(event) =>
                    void setPolicy({ accountCreationAllowed: event.target.checked })
                  }
                />
                <span>
                  <strong>{t("Allow account creation")}</strong>
                  <span className="muted-copy">
                    {t("People using an approved device can create their own account. It sees every library until you change that in Users.")}
                  </span>
                </span>
              </label>
              <label className="toggle-row">
                <input
                  type="checkbox" role="switch"
                  checked={policy.trustLoopbackClients}
                  disabled={!owner || !!busy.policy}
                  onChange={(event) =>
                    event.target.checked ? void setPolicy({ trustLoopbackClients: true }) : setConfirmDisableTrust(true)
                  }
                />
                <span>
                  <strong>{t("Trust apps on the server's computer")}</strong>
                  <span className="muted-copy">
                    {t("Apps running on the same computer as the server are approved automatically. Turning this off revokes the apps it let in (except the one making the change), so they need approval again.")}
                  </span>
                </span>
              </label>
              {confirmDisableTrust && policy.trustLoopbackClients && <div className="stack" role="group" aria-label={t("Confirm trust change")}>
                <p>{t("Turn off local trust and revoke automatically approved apps? This browser keeps its access.")}</p>
                <div className="row-actions">
                  <button type="button" className="secondary-button secondary-button--danger" disabled={!!busy.policy} onClick={async () => {
                    if (await setPolicy({ trustLoopbackClients: false })) setConfirmDisableTrust(false);
                  }}>{t("Turn off local trust")}</button>
                  <button type="button" className="secondary-button" disabled={!!busy.policy} onClick={() => setConfirmDisableTrust(false)}>{t("Cancel")}</button>
                </div>
              </div>}
              {!owner ? (
                <p className="permission-note">{t("Only the server owner can change these settings.")}</p>
              ) : null}
            </div>
          ) : policyResult.fetching ? (
            <AdminSkeleton label={t("Loading access policy…")} />
          ) : null}
        </Panel>
      </div>

      <Panel title={t("Approved devices")}>
        {approved.length === 0 ? (
          <EmptyCatalogState
            title={t("No approved clients")}
            body={t("Approved apps and browsers are listed here with when they were last seen.")}
          />
        ) : (
          <div className="table-shell">
            <table className="responsive-table" role="table" aria-label={t("Approved clients")}>
              <thead role="rowgroup">
                <tr role="row">
                  <th role="columnheader" scope="col">{t("Client")}</th>
                  <th role="columnheader" scope="col">{t("Address")}</th>
                  <th role="columnheader" scope="col">{t("Approved")}</th>
                  <th role="columnheader" scope="col">{t("Last seen")}</th>
                  <th role="columnheader" scope="col">{t("Access")}</th>
                </tr>
              </thead>
              <tbody role="rowgroup">
                {approved.map((entry) => (
                  <tr role="row" key={entry.id}>
                    <td role="cell" data-label={t("Client")}>
                      <div className="table-stack">
                        <strong>{entry.name}</strong>
                        <span>{entry.platform}</span>
                      </div>
                    </td>
                    <td role="cell" data-label={t("Address")}>{entry.remoteAddress ?? "—"}</td>
                    <td role="cell" data-label={t("Approved")}>
                      <div className="table-stack">
                        <span>{formatDateTime(entry.decidedAt)}</span>
                        <span>{entry.decidedBy ? t("by {displayName}", { displayName: entry.decidedBy.displayName }) : t("automatically")}</span>
                      </div>
                    </td>
                    <td role="cell" data-label={t("Last seen")}>{formatDateTime(entry.lastSeenAt)}</td>
                    <td role="cell" data-label={t("Access")}>
                      {entry.clientDeviceId === thisDevice ? <StatusChip tone="good">{t("This device")}</StatusChip> : confirmRevokeId === entry.id ? (
                        <div className="row-actions">
                          <button
                            className="secondary-button secondary-button--danger"
                            disabled={!!busy[entry.id]}
                            onClick={() => void revoke(entry)}
                            type="button"
                          >
                            {t("Confirm revoke")}
                          </button>
                          <button
                            className="secondary-button"
                            onClick={() => setConfirmRevokeId(null)}
                            type="button"
                          >
                            {t("Cancel")}
                          </button>
                        </div>
                      ) : (
                        <button
                          className="secondary-button"
                          disabled={!!busy[entry.id]}
                          aria-label={t("Revoke {client}", { client: clientLabel(entry) })}
                          onClick={() => setConfirmRevokeId(entry.id)}
                          type="button"
                        >
                          {t("Revoke")}
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {confirmRevokeId ? (
          <p className="muted-copy">{t("Revoking signs that client out and blocks it until it is approved again.")}</p>
        ) : null}
      </Panel>

      <Panel title={t("Denied and revoked")}>
        {rejected.length === 0 ? (
          <EmptyCatalogState
            title={t("Nothing blocked")}
            body={t("Clients you deny or revoke stay listed here so you can let them back in.")}
          />
        ) : (
          <div className="table-shell">
            <table className="responsive-table" role="table" aria-label={t("Denied and revoked clients")}>
              <thead role="rowgroup">
                <tr role="row">
                  <th role="columnheader" scope="col">{t("Client")}</th>
                  <th role="columnheader" scope="col">{t("State")}</th>
                  <th role="columnheader" scope="col">{t("Decided")}</th>
                  <th role="columnheader" scope="col">{t("Address")}</th>
                  <th role="columnheader" scope="col">{t("Access")}</th>
                </tr>
              </thead>
              <tbody role="rowgroup">
                {rejected.map((entry) => (
                  <tr role="row" key={entry.id}>
                    <td role="cell" data-label={t("Client")}>
                      <div className="table-stack">
                        <strong>{entry.name}</strong>
                        <span>{entry.platform}</span>
                      </div>
                    </td>
                    <td role="cell" data-label={t("State")}>
                      <StatusChip tone="bad">
                        {entry.state === "REVOKED" ? t("Revoked") : t("Denied")}
                      </StatusChip>
                    </td>
                    <td role="cell" data-label={t("Decided")}>
                      <div className="table-stack">
                        <span>{formatDateTime(entry.decidedAt)}</span>
                        {entry.decidedBy ? <span>{t("by {displayName}", { displayName: entry.decidedBy.displayName })}</span> : null}
                      </div>
                    </td>
                    <td role="cell" data-label={t("Address")}>{entry.remoteAddress ?? "—"}</td>
                    <td role="cell" data-label={t("Access")}>
                      <button
                        className="secondary-button"
                        disabled={!!busy[entry.id]}
                        aria-label={t("Allow {client}", { client: clientLabel(entry) })}
                        onClick={() => void approve(entry)}
                        type="button"
                      >
                        {t("Allow again")}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </PageSection>
  );
}
