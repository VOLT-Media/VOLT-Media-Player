import { useEffect, useRef, useState } from "react";
import { useQuery } from "urql";
import type { AuthSnapshot } from "@volt/web-foundation";

import { expectGraphqlResult } from "../graphql";
import { useInvalidation, useReexecuteOnInvalidation } from "../invalidation";
import { isAdmin } from "../permissions";
import { useHandleGraphqlError, useSessionClient } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, Panel } from "../ui";
import { AddPersonDialog } from "./add-person-dialog";
import { InviteButton, UserInvitesPanel } from "./user-invites";
import { UserDetails, roleLabel, seesNoLibraries, type SessionRecord, type UserRecord } from "./user-details";

export { MyAccountPage } from "./my-account-page";
export { UserHistoryPage } from "./user-history-page";

const USERS_QUERY = `
  query LoadUsers {
    users {
      id
      username
      displayName
      disabled
      role
      isOwner
      twoStepEnabled
      singleSignOnAccount
      libraryAccess { allLibraries libraryIds }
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

export function UsersPage({ auth, startAdding = false }: { auth: AuthSnapshot; startAdding?: boolean }) {
  const client = useSessionClient();
  const { invalidate } = useInvalidation();
  const [selectedUserId, setSelectedUserId] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [adding, setAdding] = useState(startAdding && isAdmin(auth));
  const [notice, setNotice] = useState("");
  const detail = useRef<HTMLDivElement>(null);

  const [usersResult, reexecuteUsers] = useQuery<{ users: UserRecord[] }>({ query: USERS_QUERY, requestPolicy: "network-only" });
  const [sessionsResult, reexecuteSessions] = useQuery<{ sessions: SessionRecord[] }>({ query: SESSIONS_QUERY, requestPolicy: "network-only" });
  useHandleGraphqlError(usersResult.error, sessionsResult.error);
  useReexecuteOnInvalidation(["identity"], reexecuteUsers);
  useReexecuteOnInvalidation(["sessions"], reexecuteSessions);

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

  const users = [...(usersResult.data?.users ?? [])].sort((left, right) =>
    Number(right.isOwner) - Number(left.isOwner) || left.displayName.localeCompare(right.displayName));
  const selectedUser = users.find(user => user.id === selectedUserId) ?? users[0] ?? null;
  const sessions = (sessionsResult.data?.sessions ?? []).filter(session => !session.revoked && session.userId === selectedUser?.id);
  const search = filter.trim().toLowerCase();
  const shown = users.filter(user => `${user.username} ${user.displayName}`.toLowerCase().includes(search));

  const choose = (id: string) => {
    setSelectedUserId(id);
    // On narrow screens the details sit below the list.
    if (window.matchMedia?.("(max-width:950px)").matches) detail.current?.scrollIntoView({ block: "start" });
  };
  const revoke = async (query: string, variables: Record<string, string>) => {
    await expectGraphqlResult(client.mutation(query, variables).toPromise());
    invalidate(["sessions", "audit"]);
  };

  return (
    <PageSection title="Users" description="Who can use this server, and what each person can see and do."
      actions={<><InviteButton />{isAdmin(auth) && <button className="primary-button" type="button" onClick={() => { setNotice(""); setAdding(true); }}>+ Add person</button>}</>}>
      {[usersResult.error, sessionsResult.error].filter(Boolean).map((error, index) => <div className="error-card" role="alert" key={index}>{error!.message}</div>)}
      {notice && <div className="notice-card" role="status">{notice}</div>}
      {adding && <AddPersonDialog onClose={() => setAdding(false)} onAdded={person => {
        setFilter("");
        setSelectedUserId(person.id);
        setNotice(`${person.displayName} can now sign in as ${person.username}.`);
      }} />}

      <UserInvitesPanel />
      {usersResult.fetching && !usersResult.data ? <AdminSkeleton label="Loading accounts…" /> : usersResult.data && <div className="manage-users-layout">
        <aside className="manage-users-rail">
          <Panel title={users.length === 1 ? "1 person" : `${users.length} people`}>
            {users.length > 6 && <label>Find a person<input type="search" value={filter} onChange={event => setFilter(event.target.value)} /></label>}
            <div className="manage-user-list">{shown.map(user =>
              <button type="button" className="manage-user-choice" key={user.id} aria-label={user.displayName} aria-describedby={`person-${user.id}`}
                aria-pressed={selectedUser?.id === user.id} onClick={() => choose(user.id)}>
                <span className="viewer-avatar" aria-hidden="true">{user.displayName.slice(0, 1).toUpperCase()}</span>
                <span><strong>{user.displayName}</strong><small id={`person-${user.id}`}>{roleLabel(user)}
                  {user.disabled ? " · Turned off" : seesNoLibraries(user) ? <em> · No libraries</em> : ""}</small></span>
              </button>)}
              {!shown.length && <p className="muted-copy">Nobody matches “{filter}”.</p>}</div>
          </Panel>
        </aside>
        <div className="stack manage-users-detail" ref={detail}>
          {selectedUser ? <UserDetails key={selectedUser.id} auth={auth} user={selectedUser} sessions={sessions}
            sessionsLoaded={Boolean(sessionsResult.data)} revoke={revoke} onRemoved={() => {
              setNotice(`${selectedUser.displayName}’s account was deleted.`);
              setSelectedUserId(null);
            }} /> : <EmptyCatalogState title="No users" body="Add the first person to this server." />}
        </div>
      </div>}
    </PageSection>
  );
}
