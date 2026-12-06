import { ConfirmAction } from "./my-account-page";
export { MyAccountPage } from "./my-account-page";
export { UserHistoryPage } from "./user-history-page";
import { isAdmin } from "../permissions";
import { AdminSkeleton } from "../ui";
import { AccountProfileSettings, type AccountProfile } from "./account-profile-settings";
import { useEffect, useRef, useState, type SyntheticEvent } from "react";
import { useQuery, type AnyVariables } from "urql";

import type { AuthSnapshot } from "@volt/web-foundation";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import { useHandleGraphqlError, useSessionClient } from "../session";
import {
  EmptyCatalogState,
  PageSection,
  Panel,
  StatusChip,
  formatTimestamp,
} from "../ui";

const USERS_QUERY = `
  query LoadUsers {
    users {
      id
      username
      displayName
      disabled
      role
      isOwner
      profileSettings { ageGroup pinEnabled maxUkAge hideUnrated }
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
    }
  }
`;

const USER_QUERY = `
  query LoadUser($id: String!) {
    user(id: $id) {
      id
      username
      displayName
      disabled
      role
      isOwner
      profileSettings { ageGroup pinEnabled maxUkAge hideUnrated }
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
    }
  }
`;

const SESSIONS_QUERY = `
  query LoadSessions {
    sessions {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
      device {
        id
        name
        platform
      }
    }
  }
`;

type UserPolicy = {
  remoteAccessAllowed: boolean;
  playbackAllowed: boolean;
  downloadAllowed: boolean;
  transcodingAllowed: boolean;
  maxActiveSessions: number | null;
};

type UserRecord = {
  id: string;
  username: string;
  displayName: string;
  disabled: boolean;
  role: "ADMIN" | "OPERATOR" | "USER";
  /** The current server owner: always an admin, never demoted or disabled. */
  isOwner: boolean;
  policy: UserPolicy;
  profileSettings?: AccountProfile;
};

const OWNER_ROW_NOTE = "The server owner is always an admin and can’t be changed here.";

type SessionRecord = {
  id: string;
  userId: string;
  deviceId: string;
  authentication: string;
  lastSeenAtMs: number;
  revoked: boolean;
  device: {
    id: string;
    name: string;
    platform: string;
  } | null;
};

function stopRowSelection(event: SyntheticEvent): void {
  event.stopPropagation();
}

/**
unMutation already shows the failure in the page's alert. */
function errorAlreadyShown(): void {}

function formatRoleLabel(role: UserRecord["role"]): string {
  return role.charAt(0) + role.slice(1).toLowerCase();
}

type NewPerson = { username: string; displayName: string; password: string };

function AddPerson({ create }: { create: (input: NewPerson) => Promise<void> }) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  if (!open) return (
    <div className="stack">
      {notice && <p role="status">{notice}</p>}
      <button className="secondary-button" type="button" onClick={() => { setNotice(""); setOpen(true); }}>Add person</button>
    </div>
  );
  return (
    <form className="stack" aria-label="Add person" onSubmit={async event => {
      event.preventDefault();
      if (busy) return;
      const fields = new FormData(event.currentTarget);
      const username = String(fields.get("username")).trim();
      const displayName = String(fields.get("displayName")).trim() || username;
      setBusy(true);
      try {
        await create({ username, displayName, password: String(fields.get("password")) });
        setNotice(`${displayName} can now sign in as ${username} on devices connected to this server.`);
        setOpen(false);
      } catch {
        // The page displays the server error. Keep the form available for retry.
      } finally {
        setBusy(false);
      }
    }}>
      <fieldset className="stack" disabled={busy}>
        <legend>Add person</legend>
        <label>Username<input name="username" autoFocus required maxLength={64} pattern="[^\s]+" title="Use a username without spaces" autoCapitalize="none" spellCheck={false} /></label>
        <label>Password<input name="password" type="password" required minLength={8} autoComplete="new-password" placeholder="At least 8 characters" /></label>
        <label>Display name (optional)<input name="displayName" /></label>
        <div className="row-actions">
          <button className="primary-button" type="submit">{busy ? "Adding…" : "Create account"}</button>
          <button className="secondary-button" type="button" onClick={() => setOpen(false)}>Cancel</button>
        </div>
      </fieldset>
    </form>
  );
}

export function UsersPage({ auth }: { auth: AuthSnapshot }) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const [selectedUserId, setSelectedUserId] = useState<string | null>(null);
  const [forceChange, setForceChange] = useState<Record<string, boolean>>({});
  const [passwordDrafts, setPasswordDrafts] = useState<Record<string, string>>({});
  const [sessionLimitDrafts, setSessionLimitDrafts] = useState<Record<string, string>>({});
  const [pendingUsers, setPendingUsers] = useState<Record<string, boolean>>({});
  const pendingUserIdsRef = useRef(new Set<string>());
  const [localError, setLocalError] = useState<string | null>(null);

  const [usersResult, reexecuteUsers] = useQuery<{ users: UserRecord[] }>({
    query: USERS_QUERY,
    requestPolicy: "network-only",
  });
  const [sessionsResult, reexecuteSessions] = useQuery<{ sessions: SessionRecord[] }>({
    query: SESSIONS_QUERY,
    requestPolicy: "network-only",
  });
  const [selectedUserResult, reexecuteSelectedUser] = useQuery<{ user: UserRecord | null }>({
    query: USER_QUERY,
    variables: { id: selectedUserId },
    pause: !selectedUserId,
    requestPolicy: "network-only",
  });

  useHandleGraphqlError(usersResult.error, sessionsResult.error, selectedUserResult.error);
  useReexecuteOnInvalidation(["identity"], reexecuteUsers);
  useReexecuteOnInvalidation(["sessions"], reexecuteSessions);
  useReexecuteOnInvalidation(["identity"], reexecuteSelectedUser, !selectedUserId);

  const users = usersResult.data?.users ?? [];
  const sessions = (sessionsResult.data?.sessions ?? []).filter(session => !session.revoked);
  const selectedUser = selectedUserResult.data?.user?.id === selectedUserId ? selectedUserResult.data.user :
    users.find(user => user.id === selectedUserId) ?? users[0] ?? null;
  const selectedSessions = sessions.filter(session => session.userId === selectedUser?.id);
  const [filter, setFilter] = useState("");

  useEffect(() => {
    if (!selectedUserId && users.length > 0) {
      setSelectedUserId(users[0]?.id ?? null);
    }
  }, [selectedUserId, users]);

  useEffect(() => {
    setSessionLimitDrafts((current) => {
      const next = { ...current };
      for (const user of users) {
        if (!pendingUsers[user.id]) {
          next[user.id] = user.policy.maxActiveSessions?.toString() ?? "";
        }
      }
      return next;
    });
  }, [pendingUsers, users]);

  useEffect(() => {
    const catchUp = () => {
      if (document.visibilityState === "visible") invalidate(["identity", "sessions"]);
    };
    document.addEventListener("visibilitychange", catchUp);
    window.addEventListener("online", catchUp);
    return () => {
      document.removeEventListener("visibilitychange", catchUp);
      window.removeEventListener("online", catchUp);
    };
  }, [invalidate]);

  const refreshAll = () => {
    invalidate(["identity", "sessions", "audit"]);
  };

  const runMutation = async <TData, TVariables extends AnyVariables>(
    query: string,
    variables: TVariables,
    domains: Array<"identity" | "sessions" | "audit">,
  ): Promise<TData> => {
    setLocalError(null);
    try {
      const data = await expectGraphqlResult<TData, TVariables>(
        client.mutation(query, variables).toPromise(),
      );
      invalidate(domains);
      return data;
    } catch (error) {
      const message = graphqlErrorMessage(error as Error);
      setLocalError(message);
      throw error;
    }
  };

  const withUserMutation = async <TData,>(
    userId: string,
    action: () => Promise<TData>,
  ): Promise<TData | null> => {
    if (pendingUserIdsRef.current.has(userId)) {
      return null;
    }
    pendingUserIdsRef.current.add(userId);
    setPendingUsers((current) => ({ ...current, [userId]: true }));
    try {
      return await action();
    } finally {
      pendingUserIdsRef.current.delete(userId);
      setPendingUsers((current) => ({ ...current, [userId]: false }));
    }
  };

  const setUserPolicy = async (
    user: UserRecord,
    overrides: Partial<UserPolicy>,
    domains: Array<"identity" | "sessions" | "audit"> = ["identity", "audit"],
  ) =>
    withUserMutation(user.id, () =>
      runMutation(
        `
          mutation SetUserPolicy($input: SetUserPolicyInput!) {
            setUserPolicy(input: $input) {
              id
            }
          }
        `,
        {
          input: {
            userId: user.id,
            remoteAccessAllowed: overrides.remoteAccessAllowed ?? user.policy.remoteAccessAllowed,
            playbackAllowed: overrides.playbackAllowed ?? user.policy.playbackAllowed,
            downloadAllowed: overrides.downloadAllowed ?? user.policy.downloadAllowed,
            transcodingAllowed: overrides.transcodingAllowed ?? user.policy.transcodingAllowed,
            maxActiveSessions: overrides.maxActiveSessions !== undefined
              ? overrides.maxActiveSessions
              : user.policy.maxActiveSessions,
          },
        },
        domains,
      ),
    );

  return (
    <PageSection
      title="Manage users"
      description="Manage accounts, playback permissions, and signed-in devices."
    >
      {localError ? <div className="error-card" role="alert">{localError}</div> : null}
      {[usersResult.error, sessionsResult.error, selectedUserResult.error].filter(Boolean).map((error, index) => <div className="error-card" role="alert" key={index}>{error!.message}</div>)}

      <div className="manage-users-layout">
        <aside className="manage-users-rail">
          <Panel title="Accounts">
            <label>Find a user<input type="search" value={filter} onChange={event => setFilter(event.target.value)} /></label>
            <div className="manage-user-list">{users.filter(user => `${user.username} ${user.displayName}`.toLowerCase().includes(filter.trim().toLowerCase())).map(user =>
              <button type="button" className="manage-user-choice" key={user.id} aria-label={user.displayName} aria-pressed={selectedUser?.id === user.id} onClick={() => setSelectedUserId(user.id)}>
                <span className="viewer-avatar" aria-hidden="true">{user.displayName.slice(0,1).toUpperCase()}</span>
                <span><strong>{user.displayName}</strong><small>{user.isOwner ? "Owner" : formatRoleLabel(user.role)}</small></span>
              </button>)}</div>
          {isAdmin(auth) && <AddPerson create={async input => {
            const data = await runMutation<{ createUser: { id: string } }, { input: NewPerson }>(
              `mutation CreateUser($input: CreateUserInput!) { createUser(input: $input) { id } }`,
              { input }, ["identity", "audit"],
            );
            setSelectedUserId(data.createUser.id);
          }} />}
          </Panel>
        </aside>
        <div className="stack manage-users-detail">
        <Panel title={selectedUser?.displayName ?? "Account access"}>
          {usersResult.fetching && !usersResult.data ? <AdminSkeleton label="Loading accounts…" /> : usersResult.error && !usersResult.data ? null : users.length === 0 ? (
            <EmptyCatalogState
              title="No users"
              body="Volt has not created any user accounts for this server yet."
            />
          ) : (
            <div className="table-shell manage-user-permissions">
              <table className="responsive-table" role="table">
                <thead role="rowgroup">
                  <tr role="row">
                    <th role="columnheader" scope="col">User</th>
                    <th role="columnheader" scope="col">Role</th>
                    <th role="columnheader" scope="col">Disabled</th>
                    <th role="columnheader" scope="col">Remote</th>
                    <th role="columnheader" scope="col">Playback</th>
                    <th role="columnheader" scope="col">Downloads</th>
                    <th role="columnheader" scope="col">Max sessions</th>
                    <th role="columnheader" scope="col">Password</th>
                  </tr>
                </thead>
                <tbody role="rowgroup">
                  {(selectedUser ? [selectedUser] : []).map((user) => {
                    // The owner row is read-only: role and access are fixed.
                    const rowBusy = !!pendingUsers[user.id] || user.isOwner;
                    return (
                      <tr role="row"
                        key={user.id}
                        className={selectedUserId === user.id ? "selected-row" : undefined}
                        onClick={() => setSelectedUserId(user.id)}
                      >
                      <td role="cell" data-label="User">
                        <div className="table-stack">
                          <strong>{user.displayName}</strong>
                          <span>{user.username}</span>
                          {user.isOwner ? <span title={OWNER_ROW_NOTE}><StatusChip tone="accent">Owner</StatusChip></span> : null}
                        </div>
                      </td>
                      <td role="cell" data-label="Role">
                        {user.isOwner ? (
                          <span className="muted-copy" title={OWNER_ROW_NOTE}>{formatRoleLabel(user.role)}</span>
                        ) : (
                        <select
                          disabled={rowBusy}
                          aria-label={`Role for ${user.username}`}
                          value={user.role}
                          onClick={stopRowSelection}
                          onChange={async (event) => {
                            await withUserMutation(user.id, () =>
                              runMutation(
                                `
                                  mutation SetUserRole($userId: String!, $role: AssignableRoleType!) {
                                    setUserRole(userId: $userId, role: $role) {
                                    id
                                  }
                                }
                              `,
                                { userId: user.id, role: event.target.value },
                                ["identity", "audit"],
                              ),
                            ).catch(errorAlreadyShown);
                          }}
                        >
                          <option value="USER">{formatRoleLabel("USER")}</option>
                          {user.role === "OPERATOR" ? (
                            // Legacy role: shown as-is, but only User or Admin can be picked.
                            <option value="OPERATOR" disabled>{formatRoleLabel("OPERATOR")}</option>
                          ) : null}
                          <option value="ADMIN">{formatRoleLabel("ADMIN")}</option>
                        </select>
                        )}
                      </td>
                      <td role="cell" data-label="Disabled">
                        <input
                          aria-label={`Disable ${user.username}`}
                          checked={user.disabled}
                          disabled={rowBusy}
                          onClick={stopRowSelection}
                          onChange={async (event) => {
                            await withUserMutation(user.id, () =>
                              runMutation(
                                `
                                  mutation SetUserDisabled($userId: String!, $disabled: Boolean!) {
                                    setUserDisabled(userId: $userId, disabled: $disabled) {
                                    id
                                  }
                                }
                              `,
                                { userId: user.id, disabled: event.target.checked },
                                ["identity", "sessions", "audit"],
                              ),
                            ).catch(errorAlreadyShown);
                          }}
                          type="checkbox" role="switch"
                        />
                      </td>
                      <td role="cell" data-label="Remote">
                        <input
                          aria-label={`Allow remote access for ${user.username}`}
                          checked={user.policy.remoteAccessAllowed}
                          disabled={rowBusy}
                          onClick={stopRowSelection}
                          onChange={async (event) => {
                            await setUserPolicy(user, {
                              remoteAccessAllowed: event.target.checked,
                            });
                          }}
                          type="checkbox" role="switch"
                        />
                      </td>
                      <td role="cell" data-label="Playback">
                        <input
                          aria-label={`Allow playback for ${user.username}`}
                          checked={user.policy.playbackAllowed}
                          disabled={rowBusy}
                          onClick={stopRowSelection}
                          onChange={async (event) => {
                            await setUserPolicy(user, {
                              playbackAllowed: event.target.checked,
                            });
                          }}
                          type="checkbox" role="switch"
                        />
                      </td>
                      <td role="cell" data-label="Downloads">
                        <input
                          aria-label={`Allow downloads for ${user.username}`}
                          checked={user.policy.downloadAllowed}
                          disabled={rowBusy}
                          onClick={stopRowSelection}
                          onChange={async (event) => {
                            await setUserPolicy(user, {
                              downloadAllowed: event.target.checked,
                            });
                          }}
                          type="checkbox" role="switch"
                        />
                      </td>
                      <td role="cell" data-label="Max sessions">
                        <input
                          disabled={rowBusy}
                          onClick={stopRowSelection}
                          aria-label={`Maximum sessions for ${user.username}`}
                          inputMode="numeric"
                          value={sessionLimitDrafts[user.id] ?? ""}
                          onChange={(event) => {
                            setSessionLimitDrafts((current) => ({
                              ...current,
                              [user.id]: event.target.value,
                            }));
                          }}
                          onBlur={async (event) => {
                            const trimmed = event.target.value.trim();
                            if (trimmed !== "" && !/^\d+$/.test(trimmed)) {
                              setLocalError("Max active sessions must be a whole number or blank.");
                              setSessionLimitDrafts((current) => ({
                                ...current,
                                [user.id]: user.policy.maxActiveSessions?.toString() ?? "",
                              }));
                              return;
                            }
                            setLocalError(null);
                            await setUserPolicy(user, {
                              maxActiveSessions: trimmed === "" ? null : Number.parseInt(trimmed, 10),
                            });
                          }}
                        />
                      </td>
                      <td role="cell" data-label="Password">
                        <div className="password-inline">
                          <input
                            disabled={rowBusy}
                            onClick={stopRowSelection}
                            aria-label={`New password for ${user.username}`}
                            autoComplete="new-password"
                            placeholder="New password"
                            type="password"
                            value={passwordDrafts[user.id] ?? ""}
                            onChange={(event) =>
                              setPasswordDrafts((current) => ({
                                ...current,
                                [user.id]: event.target.value,
                              }))
                            }
                          />
                          <button
                            className="secondary-button"
                            disabled={rowBusy}
                            onClick={async (event) => {
                              event.stopPropagation();
                              await withUserMutation(user.id, () =>
                                runMutation(
                                  `
                                    mutation SetUserPassword($input: SetUserPasswordInput!) {
                                      setUserPassword(input: $input)
                                  }
                                `,
                                  {
                                    input: {
                                      userId: user.id,
                                      newPassword: passwordDrafts[user.id] ?? "",
                                      ...(forceChange[user.id] ? {requirePasswordChange:true} : {}),
                                    },
                                  },
                                  ["identity", "sessions", "audit"],
                                ),
                              );
                              setPasswordDrafts((current) => ({ ...current, [user.id]: "" }));
                            }}
                            type="button"
                          >
                            Set
                          </button>
                        </div>
                        <label className="checkbox-field"><input type="checkbox" disabled={rowBusy} checked={forceChange[user.id] ?? false}
                          onChange={event => setForceChange(current => ({...current, [user.id]:event.target.checked}))} />Require password change at next sign-in</label>
                      </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </Panel>

        <Panel title="Viewing &amp; security">
          {selectedUser ? (
            <div className="stack">
              <div className="status-strip">
                <StatusChip tone={selectedUser.disabled ? "bad" : "good"}>
                  {selectedUser.disabled ? "disabled" : "active"}
                </StatusChip>
                <StatusChip tone="accent">{formatRoleLabel(selectedUser.role)}</StatusChip>
                {selectedUser.isOwner ? <StatusChip tone="accent">Owner</StatusChip> : null}
              </div>
              {selectedUser.isOwner ? <p className="permission-note">{OWNER_ROW_NOTE}</p> : null}
              <AccountProfileSettings key={selectedUser.id} userId={selectedUser.id} profile={selectedUser.profileSettings}
                admin={selectedUser.role === "ADMIN"}
                editable={auth.viewer?.profile.role === "admin" && (!selectedUser.isOwner || selectedUser.id === auth.viewer.profile.id)} />
              <ConfirmAction key={`revoke-${selectedUser.id}`} label="Sign this user out everywhere"
                message={`End every signed-in session for ${selectedUser.displayName}?`} confirmLabel="Confirm sign out"
                action={async () => {
                  await runMutation("mutation RevokeUserSessions($userId: String!) { revokeUserSessions(userId: $userId) }",
                    { userId: selectedUser.id }, ["sessions", "audit"]);
                  refreshAll();
                }} />

            </div>
          ) : (
            <EmptyCatalogState
              title="Pick an account"
              body="Select a user to manage viewing limits, PIN and sign-ins."
            />
          )}
        </Panel>

        <Panel title="Signed-in devices">
          <div className="table-shell">
            <table className="responsive-table" role="table">
              <thead role="rowgroup">
                <tr role="row">
                  
                  <th role="columnheader" scope="col">User</th>
                  <th role="columnheader" scope="col">Device</th>
                  
                  <th role="columnheader" scope="col">Last seen</th>
                  <th role="columnheader" scope="col">Access</th>
                </tr>
              </thead>
              <tbody role="rowgroup">
                {sessionsResult.data && !selectedSessions.length && <tr><td colSpan={4}>No signed-in devices.</td></tr>}
                {selectedSessions.map((session) => (
                  <tr role="row" key={session.id}>
                    
                    <td role="cell" data-label="User">{users.find(user => user.id === session.userId)?.displayName ?? session.userId}</td>
                    <td role="cell" data-label="Device">
                      {session.device
                        ? `${session.device.name} (${session.device.platform})`
                        : session.deviceId}
                    </td>
                    
                    <td role="cell" data-label="Last seen">{formatTimestamp(session.lastSeenAtMs)}</td>
                    <td role="cell" data-label="Access">{session.id === auth.session?.id ? <StatusChip tone="good">This session</StatusChip> :
                      <ConfirmAction label={`Revoke ${session.device?.name ?? session.deviceId}`} message="Sign this device out? The user can sign in again with their password."
                        confirmLabel="Confirm revoke" action={() => runMutation("mutation RevokeSignedInDevice($sessionId: String!) { signOut(sessionId: $sessionId) }",
                          { sessionId: session.id }, ["sessions","audit"])} />}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Panel>
        </div>
      </div>
    </PageSection>
  );
}
