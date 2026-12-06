# Accounts, servers and client authorization

Account PINs and server-enforced viewing limits were added on 2026-09-28; see
[Account PINs and viewing limits](account-profiles-2026-09-28.md). That addition
extends sign-in and refresh inputs with an optional PIN and locks a protected
profile when switching accounts. It supersedes the unchanged-input description
below.

Status: implemented; security and mobile review updated 2026-09-26. Supersedes the single-account sign-in and the
single-endpoint connect form in the Flutter and browser players.

## Requirements

1. **Accounts.** A server holds many accounts. Each account signs in with
   **username + password** (no email — Volt accounts
   are username-only). A single client install can hold several accounts
   (on one or more servers) and switch between them from an account selector.
2. **Already connected.** A client that is already talking to a server (the
   browser player served from that server, or a native client with a saved
   server) goes straight to the account selector / sign-in.
3. **Not connected.** An external client (native app, or a web client not served
   by the server) first asks for a **hostname, or IP + port**, and connects to
   the server before any account step.
4. **More servers.** Settings → Servers lists saved servers and can add, rename,
   switch to and forget servers using the same connect flow.
5. **Client authorization.** A server must authorise a client before it shows
   **any** of its information. An unauthorised client sees only that it reached a
   Volt server and that authorisation is pending.

## Flows

### Connect (external clients)

- Input accepts `media.example.com`, `media.example.com:8096`, `192.0.2.20`,
  `192.0.2.20:7070`, `[fe80::1]:7070`, or a full `http(s)://` URL.
- Normalisation: no scheme → try `https://` then `http://`; no port → 7070 for
  `http`, 443 for `https` (explicit port always wins). Trailing paths are dropped.
- Probe `GET /api/volt/handshake`. Anything other than a valid Volt handshake is
  reported as "Not a Volt server" / "Couldn't reach …" with the resolved URL.

### Authorize this client

1. Client has a stable `clientDeviceId` (already generated per install) and calls
   `requestClientAuthorization`. The server records a **pending** client and returns
   a 6-character pairing code (unambiguous alphabet, e.g. `K7P-4QX`) and a
   requester-only client token. Persist the token immediately, including while pending.
2. Client shows a "Waiting for approval" screen: the code, the server address,
   and how to approve (admin → Clients, or `volt clients approve <code>`). It polls
   `clientAuthorizationStatus` (every 3 s, backing off to 15 s) or subscribes.
3. Approval enables the already-issued **client token** (opaque, hashed at rest,
   revocable). Pending, denied and revoked tokens cannot access server data.
   Native clients store the token securely per server and send it on every request
   as `X-Volt-Client: <token>`; browsers use the server-set `volt_client` HttpOnly cookie.
   Status polling is read-only and never returns a token.
4. Denied / revoked → client shows that state and offers to request again.

Auto-approval (no pending step):
- **First-run**: while the server has no owner, a request that is not remote
  (existing `request_is_remote` rule) is approved immediately so the owner can
  set up the server.
- **Loopback trust**: owner setting `trustLoopbackClients` (default `true`)
  approves requests from 127.0.0.1/::1.

### First-time setup (no owner yet)

After authorisation the handshake reports `ownerSetupRequired: true`. The client
shows **Create the owner account**: display name, username, password,
confirm password (min 8 chars, strength hint). On success the client is signed in as the
owner and the account is added to this client's roster.

### Sign in / account selector

- Roster = accounts saved on this client for the current server: display name,
  username, avatar/initials, last used. Stored locally; refresh tokens in secure
  storage (browser: one HttpOnly refresh cookie per account,
  `volt_refresh_token.<userId>`, so several accounts stay signed in).
- Screen shows saved account tiles → tap to resume (refresh session; if the
  refresh token is gone/expired, ask for that account's password with the username
  pre-filled). Also **Add account** (username + password) and, when the server
  allows it, **Create account** (display name, username, password).
- Long-press / menu on a tile: Sign out (keep in list), Remove from this device.
- Switching accounts from the app shell (avatar menu → Switch account) returns to
  the selector without losing the other accounts' sessions.

### Settings → Servers

List saved servers (name, address, authorisation state, accounts on it). Actions:
Add server (connect flow), Switch to, Rename (local label), Forget (removes local
tokens and accounts for it; best-effort revoke of this client on the server).

## Server contract

### Public (unauthorised) surface

Only these respond without a valid client token:

- `GET /health` (existing; must not reveal server name or paths — trim it to
  `status=ok` when the request is unauthorised).
- `GET /api/volt/handshake` → `{ "product": "volt", "protocol": 1,
  "clientAuthorization": "required" | "approved" | "pending" | "denied",
  "ownerSetupRequired": bool | null }` — `ownerSetupRequired` is `null` unless the
  client is approved. Server name, id and version are only included when approved.
- GraphQL operations: `requestClientAuthorization`, `clientAuthorizationStatus`.
- The static `/player/` and `/admin/` bundles (they contain no server data).

Everything else (GraphQL queries/mutations including `signIn`, artwork, media,
streams, subscriptions) returns `401` / `CLIENT_NOT_AUTHORIZED` without an
approved client token. Jellyfin-compat routes are **out of scope for this pass**
and keep their current behaviour; record a follow-up.

### GraphQL additions

```graphql
enum ClientAuthorizationState { PENDING APPROVED DENIED REVOKED }

type ClientAuthorizationRequest {
  state: ClientAuthorizationState!
  pairingCode: String          # only while PENDING
  clientToken: String          # only once, on the initial authorization request
  pollAfterSeconds: Int!
}

type AuthorizedClient {
  id: ID!  clientDeviceId: String!  name: String!  platform: String!
  state: ClientAuthorizationState!  pairingCode: String
  requestedAt: DateTime!  decidedAt: DateTime  lastSeenAt: DateTime
  decidedBy: User  remoteAddress: String
}

input ClientAuthorizationInput { clientDeviceId: String!  name: String!  platform: String! }

type ServerIdentity { id: ID!  name: String!  version: String!
                      ownerSetupRequired: Boolean!  accountCreationAllowed: Boolean! }

extend type Query {
  clientAuthorizationStatus(clientDeviceId: String!): ClientAuthorizationRequest!
  serverIdentity: ServerIdentity!                    # requires approved client
  clients(state: ClientAuthorizationState): [AuthorizedClient!]!   # admin
}

extend type Mutation {
  requestClientAuthorization(input: ClientAuthorizationInput!): ClientAuthorizationRequest!
  approveClient(id: ID, pairingCode: String): AuthorizedClient!     # admin
  denyClient(id: ID!): AuthorizedClient!                            # admin
  revokeClient(id: ID!): AuthorizedClient!                          # admin
  createAccount(input: CreateAccountInput!): SessionAuthenticationPayload!   # when allowed
  createAccountBrowser(input: CreateAccountInput!): BrowserSessionPayload!
  setServerAccessPolicy(input: ServerAccessPolicyInput!): ServerIdentity!   # owner
}

input CreateAccountInput { username: String!  displayName: String!  password: String!
                           device: DeviceRegistrationInput! }
input ServerAccessPolicyInput { accountCreationAllowed: Boolean  trustLoopbackClients: Boolean }
```

Existing inputs are unchanged: `SignInInput` and `BootstrapOwnerInput` stay
username + password. There is **no email** anywhere in the account model.
`createAccount` applies the same username rules as admin-created users
(uniqueness, allowed characters) and returns the same error codes.

Persistence: next migration adds an `authorized_clients` table and
`server_access_policy` settings. Accounts created via `createAccount` get the
default non-admin role/policy.
`accountCreationAllowed` defaults to `false` (owner opts in).

CLI: `volt clients list [--pending]`, `volt clients approve <code|id>`,
`volt clients deny <id>`, `volt clients revoke <id>` — for headless servers.

Audit: request, approve, deny, revoke and account creation write
audit rows like the existing identity actions.

### Implementation notes (server, 2026-09-23)

Implementation details (including the 2026-09-26 requester-token correction):

- **Migration** `0035_authorized_clients` (SQLite + PostgreSQL): `authorized_clients`
  and a single-row `server_access_policy` table (`accountCreationAllowed=false`,
  `trustLoopbackClients=true`).
- **Handshake** field names when approved: `serverId`, `serverName`, `version`
  (omitted otherwise). A client without a token can learn its pending/denied state
  by adding `?clientDeviceId=<id>` (or header `X-Volt-Client-Device-Id`); without
  either the answer is `required`. `REVOKED` is reported as `"denied"`. A client
  that has lost its credential must register a new installation identifier.
  Knowledge of a `clientDeviceId` alone never authorizes access or resets approval.
- **Tokens** look like `vc_<43 chars>` and are stored as SHA-256 hashes. The initial
  request sets `volt_client=<token>; HttpOnly; SameSite=Strict; Path=/` (plus `Secure`
  on HTTPS), even when approval is pending. Repeat requests for an existing ID
  require proof via that token and return no new credential. Browser and native
  clients recover from a lost credential by generating a new installation ID;
  the old approval and its sessions remain unchanged. This also recovers legacy
  pending installations that predate requester-bound tokens.
- **Concurrent decisions** use conditional writes. A stale request cannot undo a
  revoke or an administrator's decision. Conflicting policy changes return
  `CLIENT_STATE_CONFLICT` instead of restoring stale security settings.
- **Auto-approval** only for loopback peers **without** `Forwarded`,
  `X-Forwarded-For` or `X-Real-IP` headers, so a reverse proxy on the same host
  never auto-approves internet clients.
- **`pollAfterSeconds`** is `3` while pending and `0` otherwise.
  `pairingCode` is accepted case-insensitively with or without the dash.
- **Transitions**: approve from `PENDING`/`DENIED`/`REVOKED`; deny from `PENDING`;
  revoke from `APPROVED` (ends every session opened with that `clientDeviceId`).
  Repeating the current state is a no-op. Denied/revoked clients may request again.
- **Error codes** (`extensions.code`): `CLIENT_NOT_AUTHORIZED` (HTTP 401 from the
  gate), `NOT_FOUND` (unknown `clientDeviceId`/client id or pairing code),
  `CLIENT_STATE_CONFLICT`, `BAD_USER_INPUT`, `FORBIDDEN`, `UNAUTHENTICATED`; for
  accounts `ACCOUNT_CREATION_DISABLED`, `INVALID_USERNAME` (empty, >64 chars or
  control characters), `USERNAME_TAKEN`, `PASSWORD_TOO_SHORT` (createAccount only,
  min 8). Admin-created users now get the same `INVALID_USERNAME`/`USERNAME_TAKEN`.
- **Admin queries**: `clients` and the decisions require the users-manage
  permission. Extra admin query `serverAccessPolicy { accountCreationAllowed
  trustLoopbackClients }` backs the admin toggles. `setServerAccessPolicy` requires
  an admin (the owner role).
- **Browser refresh cookies**: `signInBrowser`, `bootstrapOwnerBrowser`,
  `createAccountBrowser` set both `volt_refresh_token` (legacy, latest account) and
  `volt_refresh_token.<userId>`. `refreshBrowserSession(userId: String)` reads the
  per-account cookie; without `userId` it reads the legacy cookie. The per-account
  cookie is always rotated; the legacy one only when it held the consumed token.
  `signOutBrowser` clears the legacy cookie and the signed-out account's cookie.
- **WebSocket** (`/graphql` subscriptions): the client token comes from the header
  or cookie on the upgrade request, or `clientToken` in the `connection_init`
  payload (next to `accessToken`) for clients that cannot set headers on sockets.
  Both incoming operations and outgoing data revalidate client approval, login
  validity and unchanged permissions. A revoked or demoted connection closes and
  must reconnect; it cannot retain its original actor privileges.
- **Gated routes**: `/graphql` (per operation), `/artwork/*`, `/media/leases/*`,
  `/artifacts/*`. `/metrics` keeps its own loopback/bearer-token rule; `/playground`
  and the `/`, `/player`, `/admin`, `/operations` redirects stay public.
- Follow-up: Jellyfin-compat routes are not gated yet.

## Roles and admins (2026-09-25)

- **Roles offered**: `USER` and `ADMIN`. `OPERATOR` stays in the model and the
  GraphQL enum for older accounts; the admin web and the apps show it as-is and
  only offer User or Admin as the next role.
- **Owner** = the first account created on the server: the earliest
  `users.created_at_ms`, ties broken by the (time-ordered UUIDv7) user id. It is
  derived, not stored. `created_at_ms` is stamped by every creation path (GraphQL
  `bootstrapOwner`, `volt users bootstrap-owner`, the Jellyfin startup wizard,
  `volt users create`) and never changes, whereas the `bootstrap_owner`
  audit/event row can be pruned by event-log retention and is missing when the
  first account was not created through bootstrap. Exposed as `User.isOwner` and
  `Viewer.isOwner`.
- **Who can change roles**: accounts with the users-manage permission (admins).
  Granting `ADMIN`, or changing/disabling/deleting an existing admin, additionally
  requires the actor to be an admin.
- **Guards** (`extensions.code`):
  - `OWNER_PROTECTED` — nobody (the owner included) can set the owner's role to
    anything but `ADMIN`, disable it or delete it. Re-affirming `ADMIN` or
    enabling it is a no-op.
  - `LAST_ADMIN` — the last enabled admin cannot be demoted, disabled or deleted
    (so an admin cannot demote themselves while they are the only one). While the
    owner exists this is normally shadowed by `OWNER_PROTECTED`; it matters for
    legacy data where the first account is not an admin. The check also runs
    inside the update transaction as a race backstop.
  - `FORBIDDEN` — a non-admin tried to grant or change the admin role.
  Refused attempts write a `DENIED` identity audit row (`action` = the attempted
  action, `resource` = the user, `summary_json.error_code`); successful changes
  keep writing `set_user_role` / `set_user_disabled` rows.
- **New mutation**: `createUser(input: { username, displayName, password,
  role })` (admin; `role` defaults to `USER`; audited as `create_user` with the
  admin as actor). Same `INVALID_USERNAME` / `USERNAME_TAKEN` codes as
  `createAccount`.
- **Apps**: admins get **Server settings** (avatar menu and Settings): Users
  (role, enable/disable, create, set password), Devices (pending codes,
  approve/deny/approve-by-code, revoke/allow again, the two access toggles),
  Libraries (status, add, rescan), Status (name, version, metadata provider) and
  "Open full server dashboard" (`<server>/admin/` in the system browser). USER
  accounts never see the entry.

## Client work

- `client/core/volt-client-core` + wasm/native bindings: handshake, client
  authorization request/poll, client token storage hook, `X-Volt-Client` header
  on every request, create account, multi-account session store
  keyed by `(serverId, userId)`.
- Flutter (`client/apps/flutter`): new flow screens — Connect → Waiting for
  approval → Owner setup | Account selector → Sign in / Create account; Settings
  → Servers; shell avatar menu → Switch account. Replace the current
  `SignInScreen` endpoint form. Follow `DESIGN.md` / `STYLE_GUIDE.md` tokens.
- Browser player (`client/apps/web`): same-origin, so skip Connect; handle the
  approval wait, owner setup, account selector, sign-in, create account.
- Admin (`client/apps/server-web`): Clients page (pending with codes, approved,
  denied/revoked; approve/deny/revoke), access policy toggles on the server
  settings page.

## Acceptance

- Fresh DB, loopback browser → auto-approved → owner setup → home.
- Second machine/LAN client → pending code → approve in admin → sign-in screen.
- Unapproved client: every data route/GraphQL op except the public surface fails
  with `CLIENT_NOT_AUTHORIZED`; handshake reveals no name/version.
- Two accounts on one client, switch between them without re-entering passwords.
- Settings → Servers: add a second server by `host:port`, switch, forget.
- Existing users sign in unchanged; revoking a client ends its sessions.
- `cargo test` for new server slices, `npm test` for web + admin, `flutter analyze`
  and widget tests for the new screens all pass.
