# Volt Architecture Manifesto

## Purpose

This document is the architectural contract for Volt.

It is written for humans and agents alike. If you are adding, changing, or reviewing a feature, this document is the default source of truth for how that work should fit into the system.

For repository automation, verification, and release flows, the default path is the repo's `xtask` entrypoint. Humans and agents should prefer `cargo xtask ...` over ad hoc shell commands when the task already exists there.

This is intentionally opinionated. Volt should feel coherent because the architecture is coherent. We do not let each feature invent its own model, transport, lifecycle, or source of truth.

If a proposed change conflicts with this document, the burden is on the change to justify why the architecture should evolve. We do not drift into a new architecture accidentally.

Detailed follow-on documents such as the GraphQL schema surface, authorization model, and ADRs refine these rules for their specific areas, but they do not override this manifesto silently.

Frontend and visual work is also governed by [STYLE_GUIDE.md](./STYLE_GUIDE.md). Any human or agent doing frontend work should read the universal manifesto in that guide and the relevant client or technology section before designing or implementing UI.

## What Volt Is

Volt is a media system with two core runtime roles:

- a server that owns authoritative state, permissions, playback decisions, library state, background work, and real-time events
- a shared client core that owns transport, authentication, subscriptions, local projection state, and playback coordination across many platforms

The server is the authority. Clients are smart, but they are not the source of truth.

Volt is currently focused on personal media libraries and media playback.

For now, Volt does not target:

- live TV
- DVR workflows
- IPTV ingestion or guide management

## Architectural Priorities

When tradeoffs appear, prefer:

- the smallest coherent change over the largest ambitious change
- coherence over local cleverness
- durability over convenience
- bounded resource usage over hidden growth
- explicit flows over hidden coupling
- semantic models over storage-shaped models
- one strong path over multiple overlapping paths
- reducing code over growing code when functionality is preserved
- simple homelab operations over premature distributed complexity

## Non-Negotiable Principles

### 1. The Server Is Authoritative

All durable truth lives on the server.

That includes:

- library state
- user and session state
- playback state
- permissions
- transcode decisions
- plugin-mediated changes

Clients may cache, project, and optimistically present state, but they do not invent durable truth. Plugins may extend behavior, but they do not become alternative authorities.

If a feature cannot clearly answer "who is authoritative for this state?", the design is not ready.

### 2. One Canonical Event Spine

Volt has one canonical event bus.

Every meaningful state change must be represented as a domain event. Those events are the shared language for:

- subscriptions
- background jobs
- plugin reactions
- internal observability
- audit projections

We do not create separate shadow event systems for different subsystems. We do not let plugins, jobs, and subscriptions each invent their own notion of what happened.

Audit history should be tied directly to this event spine. It should be a projection over canonical durable events and explicit security or authorization failures, not an unrelated side log with its own private truth.

If a feature changes durable state but emits no meaningful event, that feature is incomplete.

### 3. Durable Before Live

Live delivery is important, but durability comes first.

The rule is simple:

- durable state changes are recorded first
- durable events are recorded with them
- live fanout happens after durable intent exists

This protects reconnects, retries, crash recovery, and replayability.

A real-time system that cannot explain what happened after a restart is not reliable enough for Volt.

Operational visibility should follow the same rule. Audit entries and operator-facing history should exist because durable intent exists, not because an unrelated logging side path happened to fire.

### 4. The API Describes Intent, Not Storage

Volt uses a semantic API.

Queries should describe the views clients need. Mutations should describe business actions. Subscriptions should describe meaningful streams of change.

We do not expose raw storage structure just because it is easy. We do not let database tables, filesystem details, or process arguments leak upward into the public model unless they are genuinely part of the product contract.

The public shape of the system should reflect how people think about media, playback, users, and devices, not how the internals happen to be stored.

By default, Volt's public control plane is GraphQL.

That means:

- queries describe authoritative current state
- mutations describe semantic actions
- subscriptions describe ongoing change backed by the canonical event spine
- typed filter inputs are preferred over transport-shaped query parameter sprawl
- the schema should be product-shaped rather than crate-shaped

GraphQL is the control plane, not the byte transport.

That means GraphQL may return:

- playback decisions
- manifests and descriptors
- metadata and artifact summaries
- URLs and capability hints

But raw media bytes, image bytes, subtitle bytes, HLS segments, downloads, and similar assets should stay on dedicated HTTP delivery paths.

### 5. Subscriptions Are First-Class

Real-time behavior is not an enhancement layer bolted onto a polling system.

Volt clients should be able to:

- bootstrap current state
- subscribe to ongoing change
- reconnect without losing the narrative

The expected shape is:

- query for state
- subscribe for change
- project both into a coherent local model

If a feature needs real-time behavior, it should enter the system through the same canonical event spine rather than through a custom push path.

### 6. Single-Node by Default

Volt is designed first for a single homelab server.

That means we prefer:

- one deployable server process
- one local database
- straightforward configuration
- simple backup and restore
- clear operational behavior

Distributed complexity is not a badge of seriousness. For this product, simplicity is a feature.

We only add architectural distribution when a proven product need justifies the extra cost in reliability, support burden, and contributor complexity.

### 7. SQLite Is the Deliberate Default

Volt is SQLite-first.

This is not a temporary placeholder. It is a deliberate architectural choice that matches the product's single-node operational model.

That means:

- the system should work well with a local embedded database
- schema and write patterns should respect SQLite's strengths
- operational simplicity matters
- backup, restore, upgrade, and portability all matter
- SQLite-backed storage must not grow without bound over time
- history-oriented tables must always have an explicit rotation, rollup, or retention period

Persistence should still be cleanly separated from domain logic, but the architecture does not optimize for multiple database backends by default.

### 8. Use Proven Media Tooling

Volt does not try to out-invent the media toolchain.

Media analysis and transcoding should be delegated to mature external tools. Volt's job is to:

- inspect capabilities
- choose the right playback strategy
- supervise jobs
- expose progress and failure clearly
- enforce resource limits and cleanup

Volt owns orchestration and policy. It does not need to own codec implementation.

### 9. Plugins Are Guests, Not Peers

Plugins are powerful extensions of Volt, not alternate cores of Volt.

That means plugins must be:

- isolated
- capability-based
- versioned
- host-mediated
- observable

Plugins do not get to bypass permissions, mutate core storage directly, or create hidden side effects outside the system's normal rules.

If a plugin needs new power, the answer is to design a new host capability or hook, not to punch a hole through the architecture.

### 10. Shared Client Intelligence Lives Once

Client behavior that should be consistent across platforms must live in the shared client core.

That includes:

- authentication flows
- session handling
- API transport behavior
- subscription lifecycle
- reconnect behavior
- local projection logic
- playback session coordination

Platform layers should own rendering, native player integration, device-specific lifecycle concerns, and secure OS integrations. They should not each re-implement the product's behavior.

If a behavior should match across Android, iOS, TV, desktop, and browser, it belongs in shared client logic unless there is a compelling platform constraint.

### 11. Domain Boundaries Must Stay Explicit

Volt should grow by adding explicit domain behavior, not by accumulating a giant generic blob.

New features should have a clear home. They should say:

- what state they own
- what commands they accept
- what events they emit
- what read models they project
- what side effects they trigger

When responsibilities blur, bugs and architecture drift follow.

### 12. Security and Permissions Are Core Behavior

Authentication, authorization, and capability checks are not wrappers around the real system. They are part of the real system.

Every feature must have a clear answer to:

- who can do this
- on whose behalf it happens
- what is visible to whom
- what external effects it can cause

The architecture should make safe behavior the default path, especially for plugins, background work, and device-driven actions.

Volt should treat authentication as a session problem first, not a token-format problem first.

That means:

- server-backed session state is authoritative
- refresh and access credentials exist to carry that session across clients and devices
- JWT access tokens are acceptable, but they are transport credentials rather than the canonical permissions model
- clients should learn access shape from Volt-owned API data such as `viewer.access`, not from decoding token claims

Volt should also treat authorization as a hybrid of:

- RBAC for coarse grants
- scoped entitlements for domain boundaries such as libraries, devices, and sessions
- ABAC for request-time and object attributes
- ReBAC for ownership and control relationships

The practical rules are:

- authorization is deny-by-default
- GraphQL guards are coarse entry checks, not the final source of truth
- the service and policy layer performs the real authorization decision
- typed authorization concepts should exist inside Volt; stringly permission checks should not float through the codebase
- application code should call Volt-owned authorization APIs rather than talking directly to a policy engine

Volt's policy engine lives behind Volt-owned `auth` and `authz` layers rather than becoming a public architectural boundary. The current framework choice belongs in the authorization ADR, not in ad hoc application code.

### 13. Operational Visibility Must Be First-Class

Health, metrics, audit, and maintenance visibility are part of the product, not incidental debug output.

That means:

- operator-facing health and metrics should live in an explicit operations domain
- audit history should be structured, permissioned, and tied directly to the canonical event story
- security-relevant failures such as denied authorization or failed authentication should have explicit audit treatment
- operational surfaces should expose semantic state, bounded history, and clear maintenance actions rather than raw process internals dumped into ad hoc logs

If Volt can perform an important action but cannot explain it to an operator afterward, the architecture is incomplete.

### 14. Retention Must Be Deliberate and Bounded

Operational history is valuable, but it is not an excuse for unbounded growth.

That means:

- event retention must have an explicit culling story
- audit retention must follow the canonical event retention model rather than inventing an independent shadow archive by default
- metrics collection should prefer bounded rollups and summaries over infinite raw-history accumulation
- SQLite history tracking tables must always have a defined rotation or retention period; indefinite append-only growth is not acceptable
- the current default operational retention window for the canonical event log is `90 days`, with the audit projection following retained events
- gaps in event sequences after pruning are acceptable; monotonicity matters more than contiguity

If a durable operational history has no retention, compaction, or archival story, it is not production-ready.

### 15. Background Jobs Must Be Semantic, Observable, and Safe to Retry

Volt should not treat jobs as arbitrary closures running off to the side.

Background work should be an explicit product and domain concept with:

- a clear owning domain
- typed intent
- bounded batch or work-unit semantics
- explicit progress, success, and failure visibility where that matters
- the same authorization and service-layer rules as foreground actions when they mutate state

Startup maintenance, scheduled work, and operator-triggered jobs should all go through the same semantic architecture rather than each inventing a different execution model.

If a background task changes durable state without being explainable through the same domain and event story as foreground work, it is architectural drift.

### 16. Memory Usage Must Stay Bounded

Volt must never rely on the idea that memory can grow without limit because the server is single-node.

That means:

- caches must have explicit bounds or eviction stories
- queues, channels, and in-memory projections must have explicit caps
- APIs should paginate or stream rather than defaulting to unbounded in-memory collection
- scans, pruning, and maintenance work should use bounded batches rather than "load everything" behavior
- metrics, audit, and event history should roll up, page, or cull rather than accumulate forever in memory

If a feature cannot explain how its memory use stays bounded under sustained use, the design is not ready.

### 17. Solve Problems With the Least Necessary Code

Volt should not equate progress with code growth.

New features should be implemented with the smallest amount of code that cleanly solves the problem and fits the architecture.

That means:

- prefer extending an existing coherent path over creating a parallel subsystem
- prefer deleting, simplifying, or consolidating code when that preserves behavior
- prefer a narrow solution that fits the real requirement over a broad framework for hypothetical future needs
- treat reduction in overall codebase size, while retaining functionality, as a success

This is not a license for clever compression or unreadable shortcuts. The goal is not fewer lines at any cost. The goal is less unnecessary code, less duplication, and less surface area to maintain.

If a feature adds a large amount of code, the change should be able to explain why that code is truly necessary and why a smaller design would not have worked.

## Durable Domain Commitments

These commitments describe product areas that must remain explicit in the architecture.

They are here to keep future work from collapsing into vague "library" or "playback" buckets that slowly become monoliths.

### Media Taxonomy Must Be Explicit

Filesystem inputs do not become usable media entities by accident.

Volt must have an explicit taxonomy for how files and folders are interpreted into typed media concepts such as movies, episodes, seasons, albums, tracks, collections, and extras.

That means:

- discovery, naming, matching, and resolution logic are first-class architecture
- classification rules should live in one coherent place
- features should depend on typed media entities, not ad hoc filename parsing
- new media shapes should extend the taxonomy intentionally rather than adding one-off exceptions

If multiple parts of the system each invent their own way to recognize media, the architecture is already drifting.

Volt may reuse external scan code for filesystem walking, sidecar discovery, or scan-time hints, but that code must stay behind Volt-owned library interfaces.

That means:

- imported crates can help discover candidates, but they do not define Volt's media taxonomy
- imported crates should be wrapped by narrow adapters in the library domain
- Volt persists Volt-owned models, emits Volt-owned events, and makes Volt-owned resolution decisions
- external scan results are implementation inputs, not durable truth

### Metadata and Artwork Are First-Class Domains

Metadata is not an incidental side effect of scanning.

Volt must treat metadata and artwork as a real domain with clear ownership over:

- refresh orchestration
- provider integration
- external identifiers
- local metadata import and export
- artwork acquisition, storage, and replacement
- provenance of metadata decisions where that matters operationally

Library ingestion may trigger metadata work, but metadata should still have its own explicit concepts and flows.

Metadata backends must also stay replaceable.

Volt should speak to hosted gateways, direct provider integrations, and local metadata import through a Volt-owned backend contract. `SMG` is the first implementation behind that layer and the expected production default, but it is not the architecture itself.

That means:

- Volt owns canonical metadata, artwork decisions, external IDs, refresh state, and provenance
- hosted services are integrations, not authorities
- direct-to-provider and self-hosted-only metadata paths remain first-class supported shapes
- fallback paths may satisfy search and refresh, but they must not silently rematch an item to a different identity

### Shared Media Facts, User State, and Client Preferences Must Stay Separate

Not all persisted state means the same thing.

Volt must keep distinct the difference between:

- shared media facts about library items
- per-user state such as watch progress, favorites, and history
- per-client or per-user presentation preferences such as layout and display choices

These are related, but they do not have the same authority, lifecycle, or consumers.

When they are mixed together, it becomes hard to reason about resets, migrations, projections, permissions, and synchronization.

### Identity, Sessions, Access, and Notifications Must Stay Explicit

Identity and access are not edge concerns wrapped around the "real" product.

Volt must keep explicit concepts for:

- users and actors
- sessions and device-bound authentication state
- global entitlements
- scoped entitlements
- relationship and attribute-based access rules
- access shape exposed to clients
- notification endpoints and push registrations

Notifications should not be treated as an incidental field on a device record.

Devices answer "what is this participant?" Notifications answer "how can Volt reach it out-of-band?"

Keeping those concerns explicit is what allows Volt to make permissions current, revocation real, UI capability rendering accurate, and device or push behavior understandable.

### Devices Are Durable Participants

Devices are not just request headers or temporary connection metadata.

Volt should treat devices as durable actors with explicit ownership over:

- registration
- capabilities
- pairing or authorization flows
- playback targets
- access decisions tied to device identity
- session association where appropriate

This matters because Volt has one shared client core that will run across many platform environments with different native constraints.

### Derived Media Artifacts Must Be Managed Intentionally

Many useful playback features depend on artifacts derived from media rather than authored by users.

Volt should treat things like:

- trickplay assets
- chapter data and chapter images
- subtitle assets
- lyric assets
- preview data and segment markers
- extracted attachments and similar sidecar outputs

as first-class managed artifacts rather than mysterious files that appear on disk.

Derived artifacts should have clear stories for generation, invalidation, persistence, cleanup, and exposure through the API.

### Operations Are Part of the Product

Installation, startup, recovery, and maintenance are not external concerns.

Volt must have an explicit operational story for:

- first-run setup
- configuration changes
- migrations
- backup and restore
- scheduled or operator-triggered maintenance work
- health and readiness reporting
- metrics and telemetry rollups
- audit and activity visibility
- canonical event retention and culling

If the architecture only describes the happy path while ignoring upgrade and repair paths, it is incomplete.

### Plugin Lifecycle Is Part of the Core Product

The plugin runtime is not enough by itself.

Volt should treat plugin lifecycle as part of the core product surface, including:

- discovery and installation
- enable and disable flows
- configuration
- compatibility and version checks
- upgrade and removal
- operator visibility into what plugins are doing

This is separate from the plugin execution sandbox. Both matter.

### Verification Should Follow Domain Boundaries

Tests should grow with the architecture instead of forming a second monolith.

Volt should prefer:

- domain-focused tests near the domain they verify
- boundary tests for API, plugins, and client bindings
- end-to-end tests for the canonical flow from action to durable state to event to subscription
- parallel test directory structures over inline test modules in production files

What Volt should avoid is:

- one giant catch-all test area that mirrors no product boundary and teaches contributors nothing about where new verification belongs
- scattering large `#[cfg(test)] mod tests` blocks through production files as the default testing style

## Patterns

Patterns are reusable implementation rules that help contributors make local decisions without re-litigating architecture every time.

They sit below the non-negotiable principles and should be followed by default. If a change needs to violate a pattern, that should be called out explicitly and justified.

### 1. Serde Defines Enum Boundaries

Rust enums are the canonical representation of discrete state in Volt, and their serde form is the default boundary contract when those enums cross system boundaries.

In practice, that means:

- enums should stay strongly typed inside the codebase
- enums should have an intentional serialized representation
- there should not be free-floating stringly typed enum values in internal application code
- SQLite should persist that serialized representation rather than inventing a separate ad hoc encoding
- when GraphQL is exposing backend state that is genuinely meaningful to clients or operators, it should map the serialized enum representation rather than creating a second parallel translation

This keeps storage, transport, and application logic aligned around one stable definition of state.

This pattern does not override the rule that the API should describe intent, not storage. If an enum is purely internal or too implementation-shaped, it should stay internal. But when backend state is part of the product contract, the serde representation should be treated as the authoritative public boundary.

Volt should also avoid inventing artificial internal boundaries. The places where boundary translation is usually justified are:

- persistence
- public API

Inside the codebase, services and modules should pass typed values rather than repeatedly normalizing, cleansing, or remapping values as though every internal call were crossing a trust boundary.

The practical rule is:

- if the enum is internal, keep it internal
- if the enum is internal, keep it typed
- if the enum crosses a persistence boundary, persist the serde form
- if the enum crosses an API boundary and that state is worth exposing, expose the serde form intentionally
- if two internal components are talking to each other, prefer typed domain values over boundary DTO churn

Because of that, serialized enum variants should be treated as durable contract surface. Renaming or restructuring them is a migration concern, not a casual refactor.

### 2. Domain File Responsibilities Should Stay Clear

Volt should not treat domain folders as unordered buckets of Rust files.

When a domain grows enough to need multiple files, contributors should keep the responsibilities of those files legible and stable.

This is a default convention, not a law that every small domain must satisfy on day one. Tiny domains can start smaller and split once the code earns it. But when these files exist, they should mean roughly the same thing across the codebase.

For the standard domain shape:

- `mod.rs`: the domain entrypoint. It wires submodules together, controls visibility, and gives the rest of the crate one coherent import surface.
- `model.rs`: the core domain types. This is where typed business state and invariants live.
- `events.rs`: the domain events emitted by this area of the system.
- `service.rs`: the orchestration layer for domain behavior. This is where semantic actions are validated, policies are enforced, repositories are called, and events are emitted.
- `repository.rs`: the domain-facing persistence contract. It describes what the domain needs to load or save without committing the rest of the domain to storage details.
- `persistence.rs`: the concrete persistence implementation for the domain.
- `record.rs`: storage-shaped data structures used to map persistence data into domain models and back out again.
- `queries.rs`: the persistence queries or query helpers that support the domain's storage implementation.
- `commands.rs`: the typed semantic actions that the domain accepts as input.

The important split is:

- `model.rs` and `events.rs` describe what the domain means
- `commands.rs` and `service.rs` describe what the domain does
- `repository.rs`, `persistence.rs`, `record.rs`, and `queries.rs` describe how the domain is stored

This convention exists to prevent two common failure modes:

- giant sink files that accumulate unrelated domain behavior
- storage details leaking upward until they distort the domain model

If a domain outgrows `service.rs`, `queries.rs`, or any other file, the right move is to split further inside that domain rather than creating a cross-domain junk drawer elsewhere.

### 3. Tests Should Live Beside Domains, Not Inside Production Files

Volt should prefer a parallel test tree structure that mirrors the codebase rather than inline tests embedded in the main source files.

That means:

- default to `tests/` directories that reflect domain boundaries
- keep larger behavior tests, contract tests, and regression tests out of production modules
- let test file names describe behaviors and scenarios just like the main code does

This is a deliberate project convention even though inline Rust tests are common.

The reasons are practical:

- it keeps production files focused on production code
- it makes the test layout easier to scan for humans coming from non-Rust backgrounds
- it reinforces domain ownership in the verification structure
- it reduces the chance that large test blocks turn into yet another kind of sink file

Small inline tests are not forbidden in an absolute sense, but they should be rare exceptions for truly local behavior. The default for Volt is a parallel test folder structure.

### 4. GraphQL Should Stay Product-Shaped and Semantic

Volt should treat GraphQL as the semantic control plane for product behavior.

That means:

- root fields, domain objects, and inputs should be shaped around Volt product concepts rather than crate names or persistence buckets
- queries should answer "what is true now?"
- mutations should answer "what action is being requested?"
- subscriptions should answer "what changed?"
- typed filter inputs should be preferred over loose argument sprawl
- GraphQL should return decisions, descriptors, summaries, and URLs rather than becoming a generic byte transport

This convention exists to prevent a few common failure modes:

- schemas that mirror internal module layout rather than product semantics
- endpoint-shaped GraphQL that simply recreates REST fragmentation inside a different transport
- binary delivery and control-plane behavior collapsing into one muddled surface

If a new API addition feels like it exists mainly because a table, job, or internal subsystem already exists, the shape probably needs another pass.

### 5. Authorization Should Flow Through Typed Volt Policy APIs

Volt should not let authorization spread through the codebase as ad hoc resolver checks, token decoding rules, or string comparisons.

The default path is:

- authenticate the request and build a Volt-owned actor context
- apply coarse GraphQL guards where obvious entry checks matter
- call Volt-owned authorization APIs from services and domain logic
- let those APIs evaluate typed actions, resources, entitlements, relationships, and attributes

In practice, that means:

- clients use API access shape such as `viewer.access` and object-level allowed actions for UX hints
- JWT claims are not treated as the authoritative permission source
- object-level checks still happen in domain and service code even when GraphQL guards exist
- global and scoped entitlements should stay typed inside Volt
- Cedar policy evaluation stays behind Volt-owned `authz` interfaces

This pattern exists so authorization remains:

- centralized
- testable
- explainable
- current after revocation or entitlement changes

### 6. Repository Automation Should Flow Through `xtask`

Volt should have one obvious path for repository-level automation.

That means:

- project automation such as formatting, workspace checks, release packaging, and common developer workflows should live behind `cargo xtask ...`
- humans and agents should prefer existing `xtask` commands over inventing one-off shell scripts or long ad hoc command chains
- when a workflow becomes important enough to repeat, the right default is to add or extend an `xtask` command rather than copy-pasting terminal snippets through the codebase or docs

This rule exists for the same reasons as the rest of the architecture:

- portability across development machines matters
- one strong path is better than many overlapping paths
- shared tooling reduces drift between humans, agents, CI, and release flows

`xtask` does not replace `cargo` as the build system. It is Volt's project toolbox. Build, test, and run commands should still use normal Rust tooling underneath. The architectural rule is simply that repo automation should have one Rust-native entrypoint instead of a pile of fragile shell helpers.

### 7. Jobs Should Flow Through Domain Services, Not Around Them

Volt should not let scheduled work, startup maintenance, or operator-triggered jobs bypass the main domain architecture.

That means:

- jobs should call the same service-layer actions that foreground requests use when they are performing the same semantic work
- jobs should emit the same domain events and audit shape as equivalent foreground operations
- long-running or repeated work should declare explicit batch sizes, intervals, and stop conditions
- background loops should start only in the real server runtime, not in every CLI or helper path by accident

This keeps job behavior legible, testable, and consistent with the rest of Volt.

### 8. Bounded Resource Use Must Be Visible in the Design

Volt should make resource bounds explicit rather than implicit.

In practice, that means:

- caches should declare capacity or eviction behavior
- channels and broadcast paths should declare buffer limits
- paginated or summarized reads should be the default for large operational surfaces
- retention and rollup behavior should be part of the design for event, audit, and metrics history
- maintenance tasks should process bounded chunks rather than whole-database or whole-library loads where a chunked design is possible

If a design depends on "this probably will not get that big," it needs another pass.

## Canonical Feature Flow

New features should fit the same general flow:

1. Accept a semantic action or request.
2. Validate intent, permissions, and invariants.
3. Change authoritative state.
4. Record durable domain events describing what changed.
5. Fan those events out for subscriptions, jobs, and plugins.
6. Project client-facing views from the authoritative model.

Not every feature will touch every stage equally, but the shape should remain recognizable.

Operator-facing audit and metrics should be projections or summaries over this same flow, not parallel side channels with unrelated semantics.

If a new feature needs a custom side channel because it does not fit this flow, that is a design smell and should be challenged.

## What Good Additions Look Like

A feature fits Volt well when it:

- has one obvious source of truth
- emits clear domain events
- uses the semantic API rather than exposing internal storage details
- keeps real-time behavior on the canonical event path
- keeps taxonomy, metadata, personalization, device, artifact, and operations concerns in their proper homes
- distinguishes shared media facts from per-user state and per-client preferences
- keeps platform-specific behavior out of shared product logic
- treats plugin behavior as host-mediated extension rather than core mutation
- keeps audit, metrics, and maintenance visibility tied to the same canonical product story
- has an explicit retention and bounded-memory story for any growing history or cache
- solves the problem without unnecessary new layers, helpers, or abstractions
- remains understandable after a restart, reconnect, or retry

## Red Flags

Stop and reconsider when a change introduces any of these patterns:

- a second way to describe or distribute events
- audit logs or activity feeds that are not tied to the canonical event story
- durable state changes with no corresponding domain event
- direct plugin access to core persistence
- business logic copied into platform-specific clients
- API fields or mutations that mirror tables instead of intent
- GraphQL used to transport raw media or artifact bytes rather than control-plane decisions and descriptors
- background jobs that mutate state without going through the same event story
- jobs, schedulers, or startup tasks that invent their own progress, retry, or failure semantics outside the owning domain
- hidden side effects that happen before durable intent is recorded
- transport-specific behavior that bypasses the canonical model
- filename parsing, metadata refresh, or device capability logic duplicated outside their owning domains
- per-user preferences or progress mixed into shared media records
- derived media artifacts treated as opaque temp files with no lifecycle story
- JWT claims treated as the source of truth for UI capability rendering or authorization decisions
- permission checks scattered through resolvers or handlers instead of flowing through Volt-owned authorization APIs
- stringly typed entitlement checks or direct policy-engine calls spreading through application code
- metrics, histories, caches, or subscriptions with no explicit retention, buffer, pagination, or eviction story
- SQLite tables that accumulate historical data with no declared rotation or retention period
- features that require loading unbounded data into memory to function
- live TV, DVR, or IPTV assumptions sneaking into the current playback-focused scope
- new abstractions, wrappers, or layers that exist mainly to make the code feel more "architected"
- architecture changes made implicitly in code without being reflected here

## Guidance for Humans and Agents

When you add a feature, do not just ask "can this work?"

Ask:

- where is the authoritative state?
- is this shared media fact, per-user state, per-client preference, device state, or derived artifact state?
- what domain event tells the story of this change?
- what audit or operator-visible record explains this action afterward?
- how does the client learn about it now and after reconnect?
- what is the semantic API surface?
- is GraphQL the right control-plane surface for this, or should the bytes stay on HTTP?
- does this belong in taxonomy, metadata, personalization, devices, artifacts, operations, or plugins?
- is the authorization rule here a coarse role check, a scoped entitlement, or a relationship or attribute decision?
- does the client learn access shape through Volt-owned API fields rather than token decoding?
- does this preserve the single canonical event spine?
- if this runs in the background, does it use the same service and event path as the foreground action?
- what is the retention, batch, and bounded-memory story?
- does this keep plugins inside host-mediated boundaries?
- does this keep shared behavior shared?
- does this keep the operational story simple?

If those questions are hard to answer, the design likely needs another pass before code is written.

## Things Volt Intentionally Avoids

Volt should resist:

- microservice decomposition without proven need
- multiple competing real-time channels
- storage-shaped public contracts
- plugin escape hatches around core rules
- per-platform reinvention of shared client behavior
- architecture by accretion instead of deliberate design

Avoiding these traps is not about being conservative for its own sake. It is how Volt stays understandable as it grows.

## Final Rule

A new feature should strengthen the architecture, not merely fit inside it.

When in doubt, choose the design that makes the system more legible, more durable, and more consistent with these principles. That is how Volt stays maintainable for the long term, even as many humans and many agents contribute to it.
