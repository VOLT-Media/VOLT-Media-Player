# Volt Auth and Authorization Model

This document defines Volt's current authoritative authentication and authorization model.

It covers:

- how Volt should authenticate clients
- how Volt should model coarse and fine-grained authorization
- how RBAC, ABAC, and ReBAC fit together
- how GraphQL should surface permissions without becoming the enforcement layer
- how the chosen authorization stack should be applied in Volt

This document is intentionally opinionated. Volt should have one clear authorization story rather than a growing pile of resolver checks, plugin exceptions, and route-local special cases.

The framework decision and evaluated alternatives are recorded separately in:

- [ADR 0001: Authorization Framework](../ADR/0001-authorization-framework.md)

## Current State

The current implemented Volt authn/z baseline is:

- local-password sign-in
- server-backed durable sessions
- HS256 JWT access tokens signed with `SHA256(server_signing_seed || current_password_hash)`
- `8` hour access-token TTL
- opaque rotating refresh tokens with a `180` day sliding lifetime
- lazy in-memory password-hash caching keyed by `user_id`
- lazy in-memory caching for the durable server signing seed
- Cedar-backed coarse authorization plus Volt-owned typed service checks for scoped and relationship-aware decisions

The current public user/account model includes:

- `AssignableRole`
  - `user`
  - `operator`
  - `admin`
- `UserPolicy`
  - `remote_access_allowed`
  - `playback_allowed`
  - `download_allowed`
  - `transcoding_allowed`
  - `max_active_sessions`

The current password and account-control rules are:

- `changeMyPassword` is the self-service password path
- `setUserPassword` is the admin password path for another user
- `rotateJwtSigningKey` is an admin-only mutation that rotates the server signing seed and invalidates every currently issued access token
- admin password-set for the current authenticated user is rejected; self-service must use `changeMyPassword`
- disabling a user revokes all active sessions immediately
- setting another user's password revokes all active sessions immediately
- changing your own password revokes all other sessions but keeps the current session alive with fresh access and refresh credentials
- Volt rejects disabling the last enabled admin
- Volt rejects demoting the last enabled admin to a non-admin role
- `max_active_sessions` is enforced during sign-in and refresh, but not on every ordinary authenticated request once a session already exists

## Principles

Volt should follow these rules:

- authentication identifies the actor, session, device, and client
- authorization decides what that actor may do right now
- GraphQL may expose access shape for UI help, but GraphQL is not the source of truth
- the service and policy layer performs the real authorization decision
- authorization is deny-by-default
- scoped access matters as much as global roles
- typed authorization concepts should exist inside Volt; stringly permission checks should not float through the codebase
- authorization logic should be centralized, testable, and explainable

These rules align with current GraphQL guidance and general authorization best practice:

- [GraphQL.org on authorization](https://graphql.org/learn/authorization/)
- [OWASP Authorization Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html)
- [OWASP GraphQL Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/GraphQL_Cheat_Sheet.html)

## Authentication Model

Volt should treat authentication as a session problem first, not a token-format problem first.

### Recommended Default

Volt should use:

- server-backed sessions
- refresh tokens bound to a device/session record
- optional short-lived access tokens for API calls

That means the durable source of truth is a Volt session stored on the server. Tokens are just transport credentials for that session.

This matches the operational reality of Volt better than a fully stateless design:

- users sign out
- admins revoke sessions
- devices are durable actors
- permissions and scoped grants can change while a user stays signed in
- the server is authoritative

### JWT Position

JWT access tokens are acceptable in Volt, but they should be used narrowly.

Volt should not assume:

- that the client will decode JWT claims and use them as the UI source of truth
- that the JWT itself is the canonical permissions model
- that library-scoped grants, parental limits, tag filters, or device rights belong in token claims

RFC 9068 explicitly says the client must not depend on reading the access token content, and notes that access token content is visible to the client unless additional protection is used. RFC 8725 also recommends careful validation and explicit typing for JWTs:

- [RFC 9068](https://www.rfc-editor.org/rfc/rfc9068)
- [RFC 8725](https://www.ietf.org/rfc/rfc8725.html)

For Volt, that leads to this recommendation:

- browser clients: prefer secure HTTP-only cookies for the refresh/session path
- native and TV clients: use refresh tokens plus short-lived bearer access tokens
- if access tokens are JWTs, keep them small and coarse
- UI capability rendering should come from GraphQL `viewer.access`, not from decoding the token

### What May Go Into A JWT

If Volt issues JWT access tokens, include only stable, coarse information:

- `sub`
- `sid`
- `did`
- `exp`
- `iat`
- `jti`
- `iss`
- `aud`
- maybe a small global role or scope set

Do not put these into JWT claims:

- per-library grants
- allowed or blocked tags
- parental limits
- session-control relationships
- enabled device lists
- playlist ownership
- plugin configuration access

Those belong in Volt authorization state, not in client-readable claim blobs.

## Authorization Model

Volt should use a hybrid model:

- RBAC for coarse grants
- ABAC for request-time and object attributes
- ReBAC for ownership and sharing relationships

Pure RBAC is too weak for a media server with per-library visibility, per-device access, parental controls, user-specific playlists, and remote-control semantics.

### RBAC: Coarse Roles and Global Entitlements

Volt should keep a small role set:

- `anonymous`
- `user`
- `operator`
- `admin`

Roles are defaults and grouping tools, not the final decision mechanism.

On top of roles, Volt should define global entitlements such as:

- `USERS_READ`
- `USERS_MANAGE`
- `API_KEYS_MANAGE`
- `LIBRARY_ADMIN`
- `COLLECTIONS_MANAGE_ANY`
- `PLAYBACK_CONTROL_ANY`
- `DEVICES_MANAGE_ANY`
- `NOTIFICATIONS_MANAGE_ANY`
- `METADATA_MANAGE_ANY`
- `SUBTITLES_MANAGE_ANY`
- `LYRICS_MANAGE_ANY`
- `PLUGINS_MANAGE`
- `OPERATIONS_READ`
- `OPERATIONS_MANAGE`
- `BACKUPS_MANAGE`
- `SERVER_LIFECYCLE_MANAGE`

These are coarse grants used to answer questions like:

- can this actor administer the system?
- can this actor manage users?
- can this actor manage plugins?
- can this actor control any active session?

### ABAC: Context and Object Attributes

Volt also needs request and object attributes.

Important attributes include:

- whether the request is local or remote
- whether remote access is allowed
- parental rating limit
- tag allow/block rules
- whether playback is allowed
- whether transcoding is allowed
- whether downloading is allowed
- whether the access schedule currently permits use
- max active session limits
- device capabilities and trust state

ABAC answers questions like:

- may this user play this item from a remote connection?
- may this user see this item given its tags and rating?
- may this session continue because the user's access window is still valid?

### ReBAC: Ownership and Resource Relationships

Volt also needs explicit relationships.

Important relationships include:

- actor owns session
- actor owns device
- actor is a member of a library-scoped access set
- item belongs to library
- playlist belongs to user
- actor may control session because of a shared-device relationship

ReBAC answers questions like:

- may this user control this session?
- may this user edit this playlist?
- may this user browse this library?
- may this user manage this device?

## Why Jellyfin Validates This Model

Jellyfin's current authorization model is not just admin versus non-admin.

The reviewed codebase combines:

- coarse permission kinds in [PermissionKind.cs](https://github.com/jellyfin/jellyfin/blob/master/src/Jellyfin.Database/Jellyfin.Database.Implementations/Enums/PermissionKind.cs)
- user policy attributes in [UserPolicy.cs](https://github.com/jellyfin/jellyfin/blob/master/MediaBrowser.Model/Users/UserPolicy.cs)
- default route and policy handlers in [ApiServiceCollectionExtensions.cs](https://github.com/jellyfin/jellyfin/blob/master/Jellyfin.Server/Extensions/ApiServiceCollectionExtensions.cs) and [DefaultAuthorizationHandler.cs](https://github.com/jellyfin/jellyfin/blob/master/Jellyfin.Api/Auth/DefaultAuthorizationPolicy/DefaultAuthorizationHandler.cs)
- device access rules in [DeviceManager.cs](https://github.com/jellyfin/jellyfin/blob/master/Jellyfin.Server.Implementations/Devices/DeviceManager.cs)
- library visibility rules in [Folder.cs](https://github.com/jellyfin/jellyfin/blob/master/MediaBrowser.Controller/Entities/Folder.cs)
- session-control rules in [SessionManager.cs](https://github.com/jellyfin/jellyfin/blob/master/Emby.Server.Implementations/Session/SessionManager.cs)

Jellyfin specifically shows that Volt will need:

- global admin and operator grants
- download permission
- subtitle and lyric management permissions
- remote access permission
- playback permission
- device allowlists
- folder or library-scoped access
- remote-control rights
- shared-device control rights
- parental schedules and rating constraints
- tag-based visibility constraints
- active session limits

So yes: Volt absolutely needs domain-scoped entitlements such as library access. That is not speculative. Jellyfin already proves that a real media server grows into that shape.

## Volt Entitlement Shape

Volt should model permissions in three layers.

### 1. Global Entitlements

These are not tied to one object instance.

Examples:

- `LIBRARY_ADMIN`
- `USERS_MANAGE`
- `PLUGINS_MANAGE`
- `OPERATIONS_MANAGE`
- `PLAYBACK_CONTROL_ANY`

### 2. Scoped Entitlements

These attach to a specific resource or domain instance.

Examples:

- `library:{id}:browse`
- `library:{id}:play`
- `library:{id}:download`
- `library:{id}:metadata_manage`
- `library:{id}:delete_content`
- `library:{id}:manage`
- `device:{id}:use`
- `device:{id}:manage`
- `session:{id}:view`
- `session:{id}:control`

Volt should keep these typed internally, even if they are serialized at boundaries.

### 3. Relationship and Attribute Rules

These are not best represented as static grants.

Examples:

- actor is self
- actor owns playlist
- actor owns device
- actor and session share a controllable device
- item belongs to a blocked or allowed tag set
- item rating exceeds actor limit
- actor is currently outside the permitted access schedule

## GraphQL Integration

GraphQL should help organize authorization, but it should not become the only place authorization lives.

### The Right Split

Volt should use three layers:

1. request authentication before GraphQL execution
2. coarse GraphQL entry guards
3. service-layer policy enforcement

### Request Context

Each GraphQL request should resolve an `ActorContext` that contains:

- actor id
- session id
- device id
- authentication method
- coarse role set
- global entitlements
- network context
- policy-relevant flags needed often enough to cache safely

### GraphQL-Level Guarding

GraphQL should perform coarse entry checks such as:

- only admins can manage plugins
- only operators or admins can run backups
- only authenticated users can modify playback state

This keeps the schema honest and avoids obviously invalid calls reaching deep into the app.

### Service-Layer Enforcement

The real authorization decision still belongs in Volt services and policy evaluators.

Examples:

- `libraryItem(id)` still checks whether the actor may see that item
- `playbackSession(id)` still checks ownership or elevated control rights
- `setFavorite(itemId)` still checks the actor's ability to see and interact with that item
- `removeDevice(id)` still checks device ownership or elevated management rights

### UI Access Hints

Volt should expose permission shape for client UX, but only as hints.

Recommended GraphQL shapes:

```graphql
type ViewerAccess {
  global: [GlobalEntitlement!]!
  libraries: [LibraryAccess!]!
  devices: [DeviceAccess!]!
}

type LibraryAccess {
  libraryId: ID!
  actions: [LibraryAction!]!
}

interface AuthorizableNode {
  allowedActions: [String!]!
}
```

The client can use these to hide or show controls. The server still re-checks every action.

## Current Framework Shape

Volt uses:

- a Volt-owned `auth` layer
- a Volt-owned `authz` layer
- Cedar as the embedded policy engine
- `async-graphql` guards for coarse schema-level guardrails

The division of responsibility is:

- `volt-auth`: sessions, refresh tokens, access token issuance, actor context building
- `volt-authz`: typed actions, typed resources, typed entitlements, typed policy decisions
- Cedar: declarative policy evaluation behind `volt-authz`
- `async-graphql` guards: coarse field and subscription gating

The important rule is that application code calls Volt's typed authorization API, not Cedar directly.

### Current v1 Shape

1. `volt-auth`
   - sessions
   - refresh tokens
   - access token issuance
   - actor context building

2. `volt-authz`
   - typed entitlements
   - typed scopes
   - policy evaluator backed by Cedar
   - relationship helpers
   - Cedar entity and context mapping
   - Cedar diagnostics-to-Volt decision mapping
   - GraphQL guard adapters

3. GraphQL integration
   - use `async-graphql` guards for coarse gates
   - all object-level checks still call `authz.check(...)`

4. Persistence
   - store grants, scoped access, and policy-relevant attributes in Volt-owned SQLite tables

5. Policy assets
   - store Cedar policies in-repo as versioned policy files
   - keep a typed Rust layer responsible for constructing Cedar entities, actions, resources, and context
   - do not allow raw Cedar calls to spread through application code

### GraphQL Guarding

Volt should use `async-graphql` guards for coarse entry checks because they provide a Rust-native approximation of the field-level ergonomics people often want from annotation-heavy frameworks.

They are useful for:

- authenticated-only fields
- operator-only fields
- admin-only fields
- obvious coarse domain gates

They are not the final source of truth for object-level authorization.

### Current Re-Evaluation Point

If Volt eventually outgrows an embedded single-node authorization engine, the next re-evaluation point is:

- keep the Volt-owned typed policy interface
- preserve Cedar-compatible concepts where possible
- evaluate a separate authorization service only if Volt becomes distributed and heavily relationship-driven enough to justify it

## Keeping Authorization Out Of Resolver Soup

Volt should explicitly avoid these anti-patterns:

- `if viewer.is_admin { ... }` checks scattered across resolvers
- string permission names passed through application code
- direct resolver access to entitlement storage
- tokens treated as the UI capability registry
- GraphQL guards used as the only enforcement mechanism

Volt should prefer this shape instead:

```rust
let actor = ctx.actor();
let decision = authz.check(
    actor,
    Action::LibraryBrowse,
    Resource::Library(library_id),
    PolicyContext::graphql(),
)?;
```

Then:

- GraphQL guards call small wrappers around this
- services call the same policy layer
- tests verify decisions through the same interface
- `authz.check(...)` internally maps typed Volt concepts into Cedar requests and maps Cedar decisions back into Volt types

That is the Rust equivalent of getting some of the benefits people like from Spring Security annotations without turning Volt into annotation theater.

## Current Position

Volt treats authorization as a typed domain, not a bag of booleans.

The current authoritative position is:

- session-first authentication
- optional short-lived JWT access tokens, not JWT-driven UI logic
- RBAC for coarse grants
- scoped entitlements for domain boundaries such as libraries and devices
- ABAC for dynamic constraints such as network, ratings, tags, and schedules
- ReBAC for ownership and control relationships
- Cedar as the day-0 embedded policy engine
- `async-graphql` guards for coarse schema ergonomics
- a Volt-owned policy service as the real enforcement point

That gives Volt a strong authorization story without sacrificing single-node simplicity or scattering imperative checks throughout the codebase.
