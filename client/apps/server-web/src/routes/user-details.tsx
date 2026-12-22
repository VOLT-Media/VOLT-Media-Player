import { rich } from "@volt/web-ui";
import { msg, t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import type { AuthSnapshot } from "@volt/web-foundation";

import { useAdminMutation } from "../admin-mutation";
import { ConfirmDialog } from "../dialog";
import { isAdmin } from "../permissions";
import { Panel, StatusChip, formatTimestamp } from "../ui";
import { AccountProfileSettings, type AccountProfile } from "./account-profile-settings";
import { ALL_LIBRARIES, LibraryAccessFields, sameAccess, useLibraryChoices, type LibraryAccess } from "./library-access-fields";
import { ConfirmAction } from "./my-account-page";
import { ResetLinkButton } from "./user-invites";

export type UserPolicy = {
  remoteAccessAllowed: boolean;
  playbackAllowed: boolean;
  downloadAllowed: boolean;
  transcodingAllowed: boolean;
  maxActiveSessions: number | null;
};

export type UserRecord = {
  id: string;
  username: string;
  displayName: string;
  disabled: boolean;
  role: "ADMIN" | "OPERATOR" | "USER";
  /** The current server owner: always an admin, never demoted or disabled. */
  isOwner: boolean;
  policy: UserPolicy;
  profileSettings?: AccountProfile;
  twoStepEnabled?: boolean;
  /** Their account at the sign-in service that is connected, if any. */
  singleSignOnAccount?: string | null;
  libraryAccess?: LibraryAccess;
};

export type SessionRecord = {
  id: string;
  userId: string;
  deviceId: string;
  authentication: string;
  lastSeenAtMs: number;
  revoked: boolean;
  device: { id: string; name: string; platform: string } | null;
};

const OWNER_NOTE = msg("The server owner is always an admin and can’t be changed here.");

export function roleLabel(user: Pick<UserRecord, "role" | "isOwner">): string {
  if (user.isOwner) return t("Owner");
  return user.role === "ADMIN" ? t("Admin") : user.role === "OPERATOR" ? t("Operator") : t("User");
}

/** Whether someone can sign in but has nothing to watch. Admins always see everything. */
export function seesNoLibraries(user: UserRecord): boolean {
  return user.role !== "ADMIN" && user.libraryAccess !== undefined && !user.libraryAccess.allLibraries && user.libraryAccess.libraryIds.length === 0;
}

const SET_LIBRARY_ACCESS = `mutation SetUserLibraryAccess($userId: String!, $access: UserLibraryAccessInput!) {
  setUserLibraryAccess(userId: $userId, access: $access) { userId allLibraries libraryIds }
}`;
const SET_POLICY = `mutation SetUserPolicy($input: SetUserPolicyInput!) { setUserPolicy(input: $input) { id } }`;
const SET_DISABLED = `mutation SetUserDisabled($userId: String!, $disabled: Boolean!) { setUserDisabled(userId: $userId, disabled: $disabled) { id } }`;
const SET_ROLE = `mutation SetUserRole($userId: String!, $role: AssignableRoleType!) { setUserRole(userId: $userId, role: $role) { id } }`;
const SET_PASSWORD = `mutation SetUserPassword($input: SetUserPasswordInput!) { setUserPassword(input: $input) }`;

function LibraryAccessPanel({ user }: { user: UserRecord }) {
  const saved = user.libraryAccess;
  const { libraries, error: librariesError } = useLibraryChoices(user.role === "ADMIN");
  const { run, busy, error } = useAdminMutation();
  const [draft, setDraft] = useState<LibraryAccess | null>(null);
  const [notice, setNotice] = useState("");
  const savedKey = saved && JSON.stringify(saved);
  useEffect(() => { setDraft(null); }, [savedKey]);
  if (user.role === "ADMIN") return <Panel title={t("Libraries")}><p className="muted-copy">{t("Admins always see every library.")}</p></Panel>;
  if (!saved) return <Panel title={t("Libraries")}><p role="status">{t("Loading…")}</p></Panel>;
  const access = draft ?? saved;
  const changed = draft !== null && !sameAccess(draft, saved);
  const save = async (next: LibraryAccess) => {
    setNotice("");
    // Ticks for libraries that were deleted meanwhile would make the server refuse the list.
    const known = libraries?.map(library => library.id);
    const libraryIds = next.allLibraries ? [] : known ? next.libraryIds.filter(id => known.includes(id)) : next.libraryIds;
    if (await run(SET_LIBRARY_ACCESS, { userId: user.id, access: { allLibraries: next.allLibraries, libraryIds } }, ["identity", "audit"])) {
      setNotice(t("Saved. Apps that are already open show it after a refresh."));
    }
  };
  return <Panel title={t("Libraries")}>
    <form className="stack" onSubmit={event => { event.preventDefault(); void save(access); }}>
      {seesNoLibraries(user) && <div className="attention-note" role="status">
        <p><strong>{t("{displayName} can’t see any libraries.", { displayName: user.displayName })}</strong> {t("They can sign in, but there is nothing to watch.")}</p>
        <button type="button" className="primary-button" disabled={busy} onClick={() => void save(ALL_LIBRARIES)}>{t("Share all libraries")}</button>
      </div>}
      <LibraryAccessFields access={access} libraries={libraries} error={librariesError} disabled={busy} onChange={next => { setNotice(""); setDraft(next); }} />
      {error && <p className="error-card" role="alert">{error}</p>}
      <div className="row-actions">
        <button className="primary-button" type="submit" disabled={busy || !changed}>{busy ? t("Saving…") : t("Save libraries")}</button>
        {changed && <button className="secondary-button" type="button" disabled={busy} onClick={() => setDraft(null)}>{t("Undo changes")}</button>}
        <span role="status">{notice}</span>
      </div>
    </form>
  </Panel>;
}

function Permission({ label, help, name, checked, disabled, onChange }: {
  label: string; help: string; name: string; checked: boolean; disabled: boolean; onChange: (checked: boolean) => void;
}) {
  return <label className="toggle-row"><input type="checkbox" role="switch" aria-label={name} checked={checked} disabled={disabled}
    onChange={event => onChange(event.target.checked)} />
    <span><strong>{label}</strong><small>{help}</small></span></label>;
}

function PermissionsPanel({ user, mayChangeRole }: { user: UserRecord; mayChangeRole: boolean }) {
  const { run, busy, error, setError } = useAdminMutation();
  const saved = user.policy.maxActiveSessions?.toString() ?? "";
  const [limit, setLimit] = useState(saved);
  useEffect(() => { setLimit(saved); }, [saved]);
  const locked = busy || user.isOwner;
  const setPolicy = (change: Partial<UserPolicy>) =>
    run(SET_POLICY, { input: { userId: user.id, ...user.policy, ...change } }, ["identity", "audit"]);
  const { username } = user;
  return <Panel title={t("What they can do")}><div className="stack">
    {user.isOwner ? <p className="permission-note">{t(OWNER_NOTE)}</p> : <label>{t("Role")}
      <select aria-label={t("Role for {username}", { username })} disabled={locked || !mayChangeRole} value={user.role}
        onChange={event => void run(SET_ROLE, { userId: user.id, role: event.target.value }, ["identity", "audit"])}>
        <option value="USER">{t("User")}</option>
        {/* Legacy role: shown as it is, but only User or Admin can be picked. */}
        {user.role === "OPERATOR" && <option value="OPERATOR" disabled>{t("Operator")}</option>}
        <option value="ADMIN">{t("Admin")}</option>
      </select></label>}
    <div className="toggle-grid">
      <Permission label={t("Watch")} help={t("Play films, episodes and music.")} name={t("Allow playback for {username}", { username })}
        checked={user.policy.playbackAllowed} disabled={locked} onChange={playbackAllowed => void setPolicy({ playbackAllowed })} />
      <Permission label={t("Use away from home")} help={t("Connect from outside your network.")} name={t("Allow remote access for {username}", { username })}
        checked={user.policy.remoteAccessAllowed} disabled={locked} onChange={remoteAccessAllowed => void setPolicy({ remoteAccessAllowed })} />
      <Permission label={t("Download")} help={t("Save files to watch offline.")} name={t("Allow downloads for {username}", { username })}
        checked={user.policy.downloadAllowed} disabled={locked} onChange={downloadAllowed => void setPolicy({ downloadAllowed })} />
      <Permission label={t("Convert video")} help={t("Lets the server convert files their device can’t play. Uses your processor.")} name={t("Allow conversion for {username}", { username })}
        checked={user.policy.transcodingAllowed} disabled={locked} onChange={transcodingAllowed => void setPolicy({ transcodingAllowed })} />
    </div>
    <label>{t("Devices signed in at once")}
      <input aria-label={t("Maximum sessions for {username}", { username })} inputMode="numeric" placeholder={t("No limit")} disabled={locked} value={limit}
        onChange={event => setLimit(event.target.value)}
        onBlur={async () => {
          const typed = limit.trim();
          if (typed === saved) return;
          if (typed !== "" && !/^[1-9]\d{0,3}$/.test(typed)) {
            setError(t("Enter a whole number from 1 to 9999, or leave it empty for no limit."));
            setLimit(saved);
            return;
          }
          if (!await setPolicy({ maxActiveSessions: typed === "" ? null : Number(typed) })) setLimit(saved);
        }} /></label>
    <Permission label={t("Turn this account off")} help={t("They’re signed out and can’t sign back in. Nothing is deleted.")} name={t("Disable {username}", { username })}
      checked={user.disabled} disabled={locked} onChange={disabled => void run(SET_DISABLED, { userId: user.id, disabled }, ["identity", "sessions", "audit"])} />
    {error && <p className="error-card" role="alert">{error}</p>}
  </div></Panel>;
}

function SignInPanel({ user, self, mayResetTwoStep, sessions, currentSessionId, sessionsLoaded, revoke }: {
  user: UserRecord; self: boolean; mayResetTwoStep: boolean; sessions: SessionRecord[]; currentSessionId?: string; sessionsLoaded: boolean;
  revoke: (query: string, variables: Record<string, string>) => Promise<unknown>;
}) {
  const { run, busy, error } = useAdminMutation();
  const [password, setPassword] = useState("");
  const [forceChange, setForceChange] = useState(true);
  const [notice, setNotice] = useState("");
  return <Panel title={t("Sign-in and devices")}><div className="stack">
    {user.isOwner ? <p className="muted-copy">{t("The owner changes their own password in My account.")}</p> : <form className="stack" aria-label={t("Reset password")} onSubmit={async event => {
      event.preventDefault();
      setNotice("");
      if (await run(SET_PASSWORD, { input: { userId: user.id, newPassword: password, ...(forceChange ? { requirePasswordChange: true } : {}) } }, ["identity", "sessions", "audit"])) {
        setPassword("");
        setNotice(t("Password changed. {displayName} has to sign in again.", { displayName: user.displayName }));
      }
    }}>
      <div className="admin-inline-form"><label>{t("New password")}<input type="password" aria-label={t("New password for {username}", { username: user.username })} autoComplete="new-password" placeholder={t("At least 8 characters")}
        minLength={8} required disabled={busy} value={password} onChange={event => setPassword(event.target.value)} /></label>
        <button className="secondary-button" type="submit" disabled={busy || !password}>{busy ? t("Saving…") : t("Set password")}</button></div>
      <label className="checkbox-field"><input type="checkbox" checked={forceChange} disabled={busy} onChange={event => setForceChange(event.target.checked)} />{t("Ask them to choose their own at next sign-in")}</label>
      {error && <p className="error-card" role="alert">{error}</p>}
      <p role="status">{notice}</p>
    </form>}
    {!user.isOwner && !user.disabled && <ResetLinkButton userId={user.id} displayName={user.displayName} />}
    {user.twoStepEnabled !== undefined && <>
      <h3>{t("Two-step sign-in")}</h3>
      <p className="muted-copy">{user.twoStepEnabled ? t("On. {displayName} needs a code from an authenticator app to sign in with a password.", { displayName: user.displayName }) : t("Off. Each person can turn it on in their own account settings.")}</p>
      {user.twoStepEnabled && mayResetTwoStep && <ConfirmAction key={`two-step-${user.id}`} label={t("Turn off two-step sign-in")} confirmLabel={t("Confirm turn off")}
        message={t("Only do this if {displayName} lost their authenticator and recovery codes. Their password alone will be enough to sign in until they set it up again.", { displayName: user.displayName })}
        action={() => revoke("mutation ResetAuthenticator($userId: String!) { resetAuthenticator(userId: $userId) }", { userId: user.id })} />}
      {user.twoStepEnabled && user.isOwner && !self && <p className="muted-copy">{t("Only the owner can turn this off.")}</p>}
    </>}
    {user.singleSignOnAccount && <>
      <h3>{t("Single sign-on")}</h3>
      <p className="muted-copy">{t("Connected as {account}.", { account: user.singleSignOnAccount })}</p>
      {mayResetTwoStep && <ConfirmAction key={`single-sign-on-${user.id}`} label={t("Disconnect")} confirmLabel={t("Confirm disconnect")}
        message={t("{displayName} can’t sign in as {account} any more. They need a VOLT password, so make them a reset link if they never had one.", { displayName: user.displayName, account: user.singleSignOnAccount })}
        action={() => revoke("mutation DisconnectUserSingleSignOn($userId: String!) { disconnectUserSingleSignOn(userId: $userId) }", { userId: user.id })} />}
    </>}
    <h3>{t("Signed-in devices")}</h3>
    {!sessionsLoaded ? <p role="status">{t("Loading…")}</p> : !sessions.length ? <p className="muted-copy">{t("Not signed in anywhere.")}</p> :
      <ul className="account-device-list">{sessions.map(session => {
        const name = session.device?.name ?? session.deviceId;
        return <li key={session.id}><span><strong>{name}</strong><small>{session.device ? `${session.device.platform} · ` : ""}{t("Last seen {timestamp}", { timestamp: formatTimestamp(session.lastSeenAtMs) })}</small></span>
          {session.id === currentSessionId ? <StatusChip tone="good">{t("This session")}</StatusChip> :
            <ConfirmAction label={t("Revoke {name}", { name })} message={t("Sign this device out? They can sign in again with their password.")} confirmLabel={t("Confirm revoke")}
              action={() => revoke("mutation RevokeSignedInDevice($sessionId: String!) { signOut(sessionId: $sessionId) }", { sessionId: session.id })} />}</li>;
      })}</ul>}
    {sessions.length > 0 && <ConfirmAction key={user.id} label={t("Sign out everywhere")} confirmLabel={t("Confirm sign out")}
      message={t("End every signed-in session for {displayName}?", { displayName: user.displayName })}
      action={() => revoke("mutation RevokeUserSessions($userId: String!) { revokeUserSessions(userId: $userId) }", { userId: user.id })} />}
  </div></Panel>;
}

function RemovePanel({ user, onRemoved }: { user: UserRecord; onRemoved: () => void }) {
  const { run, busy, error, setError } = useAdminMutation();
  const [asking, setAsking] = useState(false);
  return <Panel title={t("Remove this person")}><div className="stack">
    <p className="muted-copy">{t("Deletes the account for good, with its watch history, lists and sign-ins. To keep those, turn the account off instead.")}</p>
    <div><button type="button" className="secondary-button secondary-button--danger" onClick={() => { setError(null); setAsking(true); }}>{t("Delete {displayName}", { displayName: user.displayName })}</button></div>
    {asking && <ConfirmDialog title={t("Delete {displayName}?", { displayName: user.displayName })} confirmLabel={t("Delete account")} busyLabel={t("Deleting…")} busy={busy} error={error}
      body={<p>{rich("The account {username}, its watch history, My List, playlists and sign-ins are removed. This can’t be undone. Your media files aren’t touched.", { username: <strong>{user.username}</strong> })}</p>}
      onClose={() => setAsking(false)} onConfirm={async () => {
        if (await run("mutation DeleteUser($userId: String!) { deleteUser(userId: $userId) }", { userId: user.id }, ["identity", "sessions", "audit"])) {
          setAsking(false);
          onRemoved();
        }
      }} />}
  </div></Panel>;
}

export function UserDetails({ auth, user, sessions, sessionsLoaded, revoke, onRemoved }: {
  auth: AuthSnapshot; user: UserRecord; sessions: SessionRecord[]; sessionsLoaded: boolean;
  revoke: (query: string, variables: Record<string, string>) => Promise<unknown>; onRemoved: () => void;
}) {
  const admin = isAdmin(auth);
  const self = user.id === auth.viewer?.profile.id;
  return <>
    <header className="person-heading">
      <span className="viewer-avatar" aria-hidden="true">{user.displayName.slice(0, 1).toUpperCase()}</span>
      <div><h2 tabIndex={-1} id="person-name">{user.displayName}</h2><p>{user.username}{self ? ` · ${t("You")}` : ""}</p></div>
      <div className="status-strip"><StatusChip tone={user.disabled ? "bad" : "good"}>{user.disabled ? t("Turned off") : t("Active")}</StatusChip>
        <StatusChip tone={user.role === "ADMIN" ? "accent" : "neutral"}>{roleLabel(user)}</StatusChip></div>
    </header>
    <LibraryAccessPanel user={user} />
    <PermissionsPanel user={user} mayChangeRole={admin} />
    <Panel title={t("Age limits and PIN")}>
      <AccountProfileSettings userId={user.id} profile={user.profileSettings} admin={user.role === "ADMIN"}
        editable={admin && (!user.isOwner || self)} />
    </Panel>
    <SignInPanel user={user} self={self} mayResetTwoStep={!self && !user.isOwner && (admin || user.role !== "ADMIN")} sessions={sessions} sessionsLoaded={sessionsLoaded} currentSessionId={auth.session?.id} revoke={revoke} />
    {admin && !user.isOwner && !self && <RemovePanel user={user} onRemoved={onRemoved} />}
  </>;
}
