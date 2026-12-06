# Volt Scaffold

## Intent

This document turns the architecture manifesto into a concrete repo shape.

It optimizes for:

- two visible products at the top level: `server` and `client`
- domain-first organization inside those products
- a small number of coherent crates
- explicit boundary crates only where they are actually justified
- growth by adding focused files inside domains instead of creating giant catch-all modules

This scaffold is not a command to create every file on day one. It is the intended direction of growth.

## Scaffold Rules

### 1. Organize the repo by product first

The top-level workspace should read clearly as:

- shared code
- server product
- client product

That makes it obvious to humans and agents where new work belongs before they even open a file.

### 2. Organize crates by domain, not by technical function

Do not default to crates or folders like:

- `services/`
- `repositories/`
- `dto/`
- `usecases/`

Those patterns tend to create horizontal slices of the codebase that blur ownership and produce giant sink files.

Instead, put behavior inside domain folders such as:

- `identity`
- `devices`
- `library`
- `metadata`
- `personalization`
- `playback`
- `transcode`
- `operations`
- `plugins`

### 3. Keep boundary crates explicit and rare

The boundaries that deserve dedicated crate-level treatment are the real boundaries:

- public API
- plugin API / host integration
- platform bindings

Persistence is still a real boundary, but it does not need to be a separate crate by default. For Volt, the default is to keep persistence files inside the owning domain in the main server crate.

Inside the application, prefer typed domain calls over internal DTO churn.

### 4. Prefer a few strong crates over many tiny crates

The goal is not to create a crate for every idea. Start with a few coherent crates, and use domain folders inside them.

Extract a new crate only when:

- the boundary is real
- the code is meaningfully reusable
- the dependency direction becomes clearer

### 5. Avoid giant sink files

Do not let these appear as dumping grounds:

- `app_usecase.rs`
- `service.rs` at crate root
- `repository.rs` at crate root
- `types.rs` holding unrelated domains

Small domain files are good. Giant cross-domain files are not.

## Recommended Workspace Shape

```text
Volt/
├── Cargo.toml
├── .cargo/
│   └── config.toml
├── rust-toolchain.toml
├── .gitignore
├── ARCHITECTURE.md
├── SCAFFOLD.md
├── xtask/
│   ├── Cargo.toml
│   └── src/
│       └── main.rs
├── shared/
│   └── crates/
│       ├── volt-model/
│       └── volt-test-support/
├── server/
│   ├── app/
│   └── crates/
│       ├── volt-server-core/
│       ├── volt-server-api/
│       ├── volt-plugin-api/
│       └── volt-plugin-host/
├── client/
│   ├── core/
│   ├── bindings/
│   │   ├── uniffi/
│   │   └── wasm/
│   └── apps/
│       ├── web/
│       ├── desktop/
│       ├── mobile/
│       │   ├── android/
│       │   └── ios/
│       ├── tv/
│       │   ├── androidtv/
│       │   └── appletv/
│       └── webos/
├── plugins/
│   └── examples/
│       └── metadata-demo/
└── docs/
    ├── api/
    └── plugins/
```

## Why This Shape

### `shared/`

`shared/` contains the domain model and test support that both products can use without coupling clients to server internals.

### `server/`

`server/` is one product area. It contains:

- the single `volt` binary
- runtime and admin subcommands in that same binary
- a core application crate
- an API boundary crate
- plugin contract and host crates

### `xtask/`

`xtask/` contains repo automation written in Rust instead of ad hoc shell scripts.

That is the preferred home for:

- `fmt`
- `check`
- local dev orchestration
- release packaging
- project-specific verification tasks

### `client/`

`client/` is a separate product area. It contains:

- the shared Rust client core
- platform bindings
- thin target app shells

This makes the client feel like a first-class product instead of “some crates next to the server.”

## Domain-First File Pattern

Inside a domain-oriented crate, start with folders by domain, not by layer.

The normal shape of a domain is:

```text
src/
└── library/
    ├── mod.rs
    ├── model.rs
    ├── events.rs
    ├── service.rs
    ├── repository.rs
    ├── persistence.rs
    ├── record.rs
    ├── queries.rs
    └── commands.rs
```

When a domain grows, split by behavior inside that domain:

```text
src/
└── library/
    ├── mod.rs
    ├── model.rs
    ├── events.rs
    ├── repository.rs
    ├── persistence.rs
    ├── record.rs
    ├── queries.rs
    ├── naming/
    │   ├── mod.rs
    │   ├── common.rs
    │   ├── tv.rs
    │   └── video.rs
    ├── resolvers/
    │   ├── mod.rs
    │   ├── episode.rs
    │   ├── movie.rs
    │   └── season.rs
    ├── commands/
    │   ├── mod.rs
    │   ├── add_root.rs
    │   ├── refresh_item.rs
    │   └── scan_root.rs
    ├── service/
    │   ├── mod.rs
    │   ├── mutations.rs
    │   └── reads.rs
    └── reads/
        ├── mod.rs
        ├── get_item.rs
        └── list_items.rs
```

The rule is:

- grow down into a domain folder
- split by behavior within that domain
- do not create global layer buckets
- keep persistence files with the domain they persist

## Crate-by-Crate Layout

### `shared/crates/volt-model`

Purpose:
Shared domain contracts that both server and client need: IDs, public enums, event payloads, pagination/cursor types, playback capability types, and plugin manifest contracts that are truly shared.

Files:

```text
src/
├── lib.rs
├── artifacts/
│   ├── mod.rs
│   ├── chapter.rs
│   ├── lyric.rs
│   ├── segment.rs
│   ├── subtitle.rs
│   └── trickplay.rs
├── common/
│   ├── mod.rs
│   ├── cursor.rs
│   ├── error.rs
│   ├── page.rs
│   └── time.rs
├── devices/
│   ├── mod.rs
│   ├── capability.rs
│   ├── device.rs
│   └── pairing.rs
├── events/
│   ├── mod.rs
│   ├── envelope.rs
│   └── topic.rs
├── identity/
│   ├── mod.rs
│   ├── auth.rs
│   ├── ids.rs
│   ├── session.rs
│   └── user.rs
├── library/
│   ├── mod.rs
│   ├── browse.rs
│   ├── collection.rs
│   ├── ids.rs
│   ├── item.rs
│   ├── kind.rs
│   └── source.rs
├── metadata/
│   ├── mod.rs
│   ├── artwork.rs
│   ├── external_id.rs
│   ├── provider.rs
│   ├── provenance.rs
│   └── refresh.rs
├── operations/
│   ├── mod.rs
│   ├── activity.rs
│   ├── health.rs
│   └── task.rs
├── personalization/
│   ├── mod.rs
│   ├── display.rs
│   ├── favorite.rs
│   ├── history.rs
│   └── progress.rs
├── playback/
│   ├── mod.rs
│   ├── capabilities.rs
│   ├── decision.rs
│   ├── session.rs
│   └── stream.rs
└── plugin/
    ├── mod.rs
    ├── capability.rs
    └── manifest.rs
```

Notes:

- only shared contract types go here
- no SQLite rows, GraphQL objects, or server-only policies

### `shared/crates/volt-test-support`

Purpose:
Shared builders, fixtures, fake buses, test DB helpers, and harnesses that keep tests readable without scattering bespoke helpers everywhere.

Files:

```text
src/
├── lib.rs
├── builders/
│   ├── mod.rs
│   ├── device.rs
│   ├── media_item.rs
│   ├── playback_session.rs
│   └── user.rs
├── fixtures/
│   ├── mod.rs
│   ├── artifacts.rs
│   ├── devices.rs
│   ├── library.rs
│   ├── metadata.rs
│   ├── personalization.rs
│   └── playback.rs
└── harness/
    ├── mod.rs
    ├── api.rs
    ├── event_bus.rs
    ├── persistence.rs
    └── server.rs
```

### `server/app`

Purpose:
The real `volt` binary. It should expose runtime and admin subcommands from one place while staying thin and composing the server crates rather than becoming the place where business logic lives.

Files:

```text
src/
├── main.rs
├── args.rs
├── bootstrap.rs
├── config.rs
├── shutdown.rs
├── wiring.rs
└── commands/
    ├── mod.rs
    ├── serve.rs
    ├── db.rs
    ├── library.rs
    ├── metadata.rs
    ├── operations.rs
    ├── plugins.rs
    └── users.rs
```

Notes:

- `main.rs` should mostly parse args and dispatch to subcommands
- `wiring.rs` should build the app graph, not hold domain logic
- `serve` should be a normal subcommand such as `volt serve`, not a one-off special flag
- admin and maintenance commands should live under `commands/`, but the domain logic should still live in server crates

### `server/crates/volt-server-core`

Purpose:
The server’s domain brain. This is where authoritative application behavior lives.

Files:

```text
src/
├── lib.rs
├── app.rs
├── bus/
│   ├── mod.rs
│   ├── envelope.rs
│   ├── outbox.rs
│   └── publish.rs
├── persistence/
│   ├── mod.rs
│   ├── connection.rs
│   ├── migrations.rs
│   ├── outbox.rs
│   └── setup.rs
├── identity/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── create_user.rs
│   │   ├── login.rs
│   │   └── refresh_session.rs
│   ├── events.rs
│   ├── model.rs
│   ├── policy.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   └── service.rs
├── devices/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── pair_device.rs
│   │   ├── register_device.rs
│   │   └── update_capabilities.rs
│   ├── capability.rs
│   ├── events.rs
│   ├── model.rs
│   ├── policy.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   └── service.rs
├── library/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── add_root.rs
│   │   ├── refresh_item.rs
│   │   └── scan_root.rs
│   ├── browse.rs
│   ├── events.rs
│   ├── model.rs
│   ├── naming/
│   │   ├── mod.rs
│   │   ├── audio.rs
│   │   ├── common.rs
│   │   ├── tv.rs
│   │   └── video.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── resolvers/
│   │   ├── mod.rs
│   │   ├── collection.rs
│   │   ├── episode.rs
│   │   ├── extra.rs
│   │   ├── movie.rs
│   │   └── season.rs
│   ├── persistence.rs
│   ├── scanner/
│   │   ├── mod.rs
│   │   ├── port.rs
│   │   └── scryer.rs
│   └── service.rs
├── metadata/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── refresh_item.rs
│   │   ├── refresh_library.rs
│   │   └── replace_artwork.rs
│   ├── artwork.rs
│   ├── events.rs
│   ├── model.rs
│   ├── policy.rs
│   ├── provenance.rs
│   ├── providers/
│   │   ├── mod.rs
│   │   ├── backend.rs
│   │   ├── direct.rs
│   │   ├── local.rs
│   │   ├── registry.rs
│   │   └── smg.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   ├── service.rs
│   └── source.rs
├── personalization/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── mark_played.rs
│   │   ├── report_progress.rs
│   │   ├── save_display.rs
│   │   └── toggle_favorite.rs
│   ├── display.rs
│   ├── events.rs
│   ├── history.rs
│   ├── model.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   └── service.rs
├── playback/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── begin_session.rs
│   │   ├── report_progress.rs
│   │   └── stop_session.rs
│   ├── decision.rs
│   ├── events.rs
│   ├── model.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   └── service.rs
├── artifacts/
│   ├── mod.rs
│   ├── chapters/
│   │   ├── mod.rs
│   │   ├── model.rs
│   │   └── service.rs
│   ├── events.rs
│   ├── lyrics/
│   │   ├── mod.rs
│   │   ├── model.rs
│   │   └── service.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   ├── segments/
│   │   ├── mod.rs
│   │   ├── model.rs
│   │   └── service.rs
│   ├── subtitles/
│   │   ├── mod.rs
│   │   ├── model.rs
│   │   └── service.rs
│   ├── service.rs
│   └── trickplay/
│       ├── mod.rs
│       ├── model.rs
│       └── service.rs
├── transcode/
│   ├── mod.rs
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── cancel_job.rs
│   │   └── start_job.rs
│   ├── events.rs
│   ├── model.rs
│   ├── profile.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   ├── service.rs
│   └── supervisor.rs
├── operations/
│   ├── mod.rs
│   ├── activity.rs
│   ├── backup.rs
│   ├── events.rs
│   ├── health.rs
│   ├── model.rs
│   ├── repository.rs
│   ├── record.rs
│   ├── queries.rs
│   ├── persistence.rs
│   ├── setup.rs
│   ├── tasks/
│   │   ├── mod.rs
│   │   ├── cancel_task.rs
│   │   └── run_task.rs
│   └── service.rs
└── plugins/
    ├── mod.rs
    ├── catalog.rs
    ├── compatibility.rs
    ├── config.rs
    ├── events.rs
    ├── installation.rs
    ├── model.rs
    ├── repository.rs
    ├── record.rs
    ├── queries.rs
    ├── persistence.rs
    └── service.rs
```

Notes:

- `app.rs` is for composition, not for dumping all use cases
- `bus/` and `persistence/` are the only cross-domain support folders in this crate
- each domain owns its commands, events, policies, and repository traits
- each domain also owns its persistence files instead of pushing them into a separate persistence crate
- library owns taxonomy, naming, and resolver rules rather than hiding them in generic scan code
- `library/scanner/port.rs` is a Volt-owned seam; `library/scanner/scryer.rs` is the first adapter backed by a pinned public GitHub Scryer crate
- imported Scryer scan code may do the actual filesystem walk, but Volt still owns typed candidates, persistence, and events
- metadata owns provider coordination, backend policy, provenance, and artwork lifecycle
- `metadata/policy.rs` should model `gateway_required`, `gateway_preferred`, and `direct_only`, with `gateway_preferred` as the expected production default
- `metadata/providers/backend.rs` defines the Volt-owned metadata backend contract
- `metadata/providers/smg.rs` is the first backend implementation and the recommended production default when configured
- `metadata/providers/direct.rs` is the planned self-hosted fallback family rather than a second architecture
- local metadata import and local artwork discovery stay in the metadata domain instead of being hidden inside the `SMG` adapter
- personalization owns per-user progress, favorites, history, and display preferences
- artifacts owns trickplay, subtitles, chapters, lyrics, and segment-style derived media data
- operations owns setup, backup, health, activity, and maintenance work
- plugins owns lifecycle and operator-facing plugin state, while `volt-plugin-host` owns sandbox execution
- there is intentionally no `live_tv` or `iptv` domain in the scaffold right now
- if `service.rs` in a domain grows too large, split it into behavior files inside that same domain

Additional files:

```text
migrations/
├── 0001_initial.sql
└── 0002_add_outbox.sql
```

### `server/crates/volt-server-api`

Purpose:
GraphQL boundary for the server. This crate maps semantic server behavior to queries, mutations, and subscriptions.

Files:

```text
src/
├── lib.rs
├── context.rs
├── schema.rs
├── scalars.rs
├── artifacts/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── devices/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── library/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── metadata/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── operations/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── personalization/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── playback/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
├── plugins/
│   ├── mod.rs
│   ├── mutation.rs
│   ├── query.rs
│   ├── subscription.rs
│   └── types.rs
└── viewer/
    ├── mod.rs
    ├── mutation.rs
    ├── query.rs
    ├── subscription.rs
    └── types.rs
```

Notes:

- `schema.rs` should assemble the schema, not contain everything
- GraphQL types live with the domain they expose

### `server/crates/volt-plugin-api`

Purpose:
Stable contract surface for community plugins: manifests, capabilities, hook registration, and host request/response types.

Files:

```text
src/
├── lib.rs
├── manifest/
│   ├── mod.rs
│   ├── capability.rs
│   ├── manifest.rs
│   └── version.rs
├── hooks/
│   ├── mod.rs
│   ├── events.rs
│   ├── library.rs
│   ├── metadata.rs
│   ├── notifications.rs
│   └── playback.rs
└── host/
    ├── mod.rs
    ├── error.rs
    ├── request.rs
    └── response.rs
```

### `server/crates/volt-plugin-host`

Purpose:
Extism host integration and capability enforcement for installed plugins.

Files:

```text
src/
├── lib.rs
├── catalog/
│   ├── mod.rs
│   ├── installed.rs
│   └── validation.rs
├── runtime/
│   ├── mod.rs
│   ├── extism.rs
│   └── lifecycle.rs
├── capabilities/
│   ├── mod.rs
│   ├── config.rs
│   ├── events.rs
│   ├── http.rs
│   ├── logging.rs
│   └── state.rs
└── hooks/
    ├── mod.rs
    ├── dispatch.rs
    └── subscriptions.rs
```

### `client/core`

Purpose:
Shared Rust client engine used by every platform shell.

Files:

```text
src/
├── lib.rs
├── client.rs
├── auth/
│   ├── mod.rs
│   ├── commands.rs
│   ├── state.rs
│   └── sync.rs
├── artifacts/
│   ├── mod.rs
│   ├── queries.rs
│   ├── state.rs
│   ├── subtitles.rs
│   └── trickplay.rs
├── devices/
│   ├── mod.rs
│   ├── capabilities.rs
│   ├── pairing.rs
│   ├── registration.rs
│   └── state.rs
├── library/
│   ├── mod.rs
│   ├── projections.rs
│   ├── queries.rs
│   └── state.rs
├── metadata/
│   ├── mod.rs
│   ├── artwork.rs
│   ├── refresh.rs
│   └── state.rs
├── personalization/
│   ├── mod.rs
│   ├── display.rs
│   ├── history.rs
│   ├── progress.rs
│   └── state.rs
├── playback/
│   ├── mod.rs
│   ├── commands.rs
│   ├── coordinator.rs
│   ├── player.rs
│   └── state.rs
├── sync/
│   ├── mod.rs
│   ├── cursor.rs
│   ├── events.rs
│   └── reconnect.rs
├── api/
│   ├── mod.rs
│   ├── auth.rs
│   ├── graphql.rs
│   └── websocket.rs
└── storage/
    ├── mod.rs
    ├── cache.rs
    ├── preferences.rs
    └── secure.rs
```

Notes:

- the client core is still domain-first
- `api/` and `storage/` are real boundary folders, not an excuse for layer-first layout everywhere else
- the client should mirror the durable domains that clients actually see, especially devices, metadata, and personalization
- platform-specific UI logic should not live here

### `client/bindings/uniffi`

Purpose:
Thin UniFFI export layer for mobile, Apple, and other native clients that need FFI.

Files:

```text
src/
├── lib.rs
├── error.rs
└── exports/
    ├── mod.rs
    ├── auth.rs
    ├── devices.rs
    ├── library.rs
    └── playback.rs
```

Additional files:

```text
build.rs
uniffi.toml
```

Notes:

- bindings should adapt `volt-client-core`, not duplicate its logic

### `client/bindings/wasm`

Purpose:
Thin WASM export layer for browser clients.

Files:

```text
src/
├── lib.rs
└── exports/
    ├── mod.rs
    ├── auth.rs
    ├── devices.rs
    ├── library.rs
    └── playback.rs
```

Notes:

- this crate should stay focused on WASM interop and exported surface area

## Client App Shells

`client/apps/` is where platform-specific shells live.

The important rule is that these are shells, not duplicate product brains.

Suggested early shape:

```text
client/apps/
├── web/
│   ├── README.md
│   ├── package.json
│   └── src/
│       ├── bootstrap.ts
│       └── main.ts
├── desktop/
│   └── README.md
├── mobile/
│   ├── android/
│   │   └── README.md
│   └── ios/
│       └── README.md
├── tv/
│   ├── androidtv/
│   │   └── README.md
│   └── appletv/
│       └── README.md
└── webos/
    └── README.md
```

Not every client app needs to exist in the first commit. `web/` and `desktop/` are the best early shells because they make iteration fastest.

## Verification Layout

Each crate should own tests that mirror its domains and boundaries.

Do not hide most verification in one giant `tests.rs`, `integration.rs`, or `smoke.rs` file.
Do not default to inline `#[cfg(test)] mod tests` blocks inside production files.

For Volt, the preferred testing style is a parallel folder structure in `tests/` that mirrors the product and domain layout.

Suggested shape:

```text
shared/crates/volt-model/tests/
├── devices/
├── library/
├── metadata/
├── personalization/
└── playback/

server/crates/volt-server-core/tests/
├── devices/
├── identity/
├── library/
├── metadata/
├── operations/
├── personalization/
├── playback/
├── plugins/
└── artifacts/

server/crates/volt-server-api/tests/
├── devices/
├── library/
├── metadata/
├── operations/
├── personalization/
├── playback/
└── plugins/

client/core/tests/
├── auth/
├── devices/
├── library/
├── metadata/
├── personalization/
└── playback/

server/app/tests/
├── bootstrap.rs
├── library_scan.rs
└── subscriptions.rs
```

Rules:

- add tests in the domain they verify
- prefer one file per behavior or contract over catch-all suites
- prefer parallel `tests/` trees over inline test modules in production files
- keep `volt-test-support` focused on fixtures and harnesses, not as a replacement for real domain tests
- add end-to-end coverage for the canonical path from command to durable state to event to subscription
- use inline tests only as rare exceptions for tiny local behavior where a separate test file would add noise

## Suggested Bootstrap Order

Build this by vertical slices, but let the repo structure show both products from the start.

### Phase 0: Workspace Skeleton

Create:

- top-level workspace
- `shared/`
- `server/`
- `client/`
- scripts and docs directories

### Phase 1: Shared Model and Product Entry Points

Create:

- `volt-model`
- `server/app`
- `volt-server-core`
- `volt-server-api`
- `client/core`
- bindings placeholders

At this point the repo already reads as two products with a shared model.

### Phase 2: First Server Vertical Slice

Prove the core loop with the smallest real feature:

- boot server
- open SQLite
- expose GraphQL
- implement `server.status` or `viewer`
- publish one subscription event

### Phase 3: First Client Vertical Slice

Build the smallest real client slice:

- initialize client core
- connect to server
- run one query
- attach one subscription
- expose it through web or desktop shell

### Phase 4: Library Slice

Add:

- library root management
- scanning through a Volt-owned scanner port with the Scryer-backed adapter as the first implementation
- typed file resolution and naming rules
- metadata backend abstraction with `SMG` as the first implementation
- metadata refresh, provenance, and artwork handling
- persisted media items
- live library events

### Phase 5: Devices and Personalization Slice

Add:

- device registration and capability reporting
- pairing or sign-in handoff flows as needed
- per-user playback progress
- favorites, history, and display preferences
- subscriptions for user-specific state changes

### Phase 6: Playback, Artifacts, and Transcode Slice

Add:

- playback session creation
- capability negotiation
- direct play vs transcode decisions
- `ffmpeg` supervision
- playback progress events
- first managed artifacts such as trickplay, subtitles, or chapters

### Phase 7: Operations and Plugin Slice

Add:

- backup and restore flows
- migrations and setup flows
- maintenance tasks and activity visibility
- plugin manifests
- install, enable, disable, configure, and update flows
- host capability enforcement
- event subscriptions for plugins
- one example plugin

## First Commands I Would Run

If we wanted to materialize this scaffold, the first pass would look roughly like:

```bash
cargo new shared/crates/volt-model --lib
cargo new shared/crates/volt-test-support --lib
cargo new server/app --bin --name volt
cargo new server/crates/volt-server-core --lib
cargo new server/crates/volt-server-api --lib
cargo new server/crates/volt-plugin-api --lib
cargo new server/crates/volt-plugin-host --lib
cargo new client/core --lib --name volt-client-core
cargo new client/bindings/uniffi --lib --name volt-client-uniffi
cargo new client/bindings/wasm --lib --name volt-client-wasm
mkdir -p client/apps/web/src
mkdir -p client/apps/desktop
mkdir -p client/apps/mobile/android
mkdir -p client/apps/mobile/ios
mkdir -p client/apps/tv/androidtv
mkdir -p client/apps/tv/appletv
mkdir -p client/apps/webos
mkdir -p plugins/examples/metadata-demo
mkdir -p scripts docs/api docs/plugins
```

## Dependency Direction

The dependency flow should stay clean:

- `volt-model` sits near the bottom
- `volt-server-core` and `volt-client-core` depend on `volt-model`
- `volt-server-api` depends on `volt-model` and `volt-server-core`
- `volt-plugin-api` depends on `volt-model`
- `volt-plugin-host` depends on `volt-plugin-api`, `volt-model`, and `volt-server-core`
- `volt-server-core` may depend on pinned public GitHub Scryer crates as implementation dependencies behind narrow adapters in `library/scanner/` and `metadata/providers/`
- no shared crate, client crate, or public API crate should depend directly on Scryer crates
- bindings depend on `volt-client-core`
- app shells depend on bindings or client core, not the other way around

Bad examples:

- `volt-model` depending on server internals
- client core depending on SQLite code
- GraphQL types leaking into the shared model
- plugins reaching into persistence directly
- Volt domain models or repository contracts being replaced by imported Scryer types

## Minimal v0 Slice

The first scaffolded milestone should be narrow and end-to-end:

1. Start the server.
2. Open SQLite.
3. Expose GraphQL over HTTP and subscriptions.
4. Boot a web or desktop client shell.
5. Run a query from the client core.
6. Receive one subscription event.
7. Add a media root.
8. Scan it and surface the results.

If the scaffold supports that slice cleanly, the shape is healthy.

## Suggested Early Tech Choices

These are not the only valid choices, but they fit the architecture:

- async runtime: `tokio`
- HTTP server: `axum`
- GraphQL: `async-graphql`
- database: `sqlx` with SQLite
- serialization: `serde`
- logging/metrics: `tracing`
- plugin runtime: `extism`
- mobile/native bindings: `uniffi`
- browser bindings: `wasm-bindgen`

## What Not To Scaffold Yet

To keep the first pass lean, avoid:

- a crate per tiny concern
- multiple database backends
- a separate REST API
- platform shells for every target in the first commit
- live TV, DVR, or IPTV scaffolding
- a full hosted plugin marketplace before the local plugin lifecycle is solid
- giant framework layers for hypothetical future features

The better move is to establish:

- one shared model
- one server core
- one client core
- a real API boundary and in-crate persistence boundaries
- domain-first growth inside those crates
