# ADR 0001: Authorization Framework

- Status: Accepted
- Date: 2026-04-11

## Context

Volt needs a real authorization framework from the beginning.

This is not just a matter of coarse admin checks. Volt's product shape already implies:

- library-scoped access
- playback and download controls
- session and device ownership
- parental and tag-based visibility rules
- operator-only plugin and maintenance actions
- GraphQL field-level ergonomics without resolver soup

Jellyfin's current server code validates that these concerns become real very quickly. Its current model combines:

- coarse permissions
- user policy attributes
- folder and tag visibility rules
- remote-access rules
- device access rules
- session-control relationships

Volt also has two architectural constraints that matter here:

- it is a single-node Rust application by default
- the server is authoritative and should not depend on clients decoding tokens or enforcing permission logic

We want a solution that keeps authorization:

- declarative where possible
- embedded in-process
- compatible with typed Rust domain models
- compatible with GraphQL guard ergonomics
- resistant to turning into many scattered imperative checks

## Decision

Volt will use **Cedar** as its day-0 embedded authorization policy engine.

Volt will pair Cedar with:

- a Volt-owned `auth` layer for sessions, tokens, and actor context
- a Volt-owned `authz` layer for typed entitlements, typed resources, and policy evaluation
- `async-graphql` guards for coarse schema entry checks

The real enforcement boundary is the Volt `authz` service, not GraphQL guards and not Cedar calls scattered throughout the codebase.

That means:

- application code calls typed `authz.check(...)`
- `volt-authz` maps typed Volt actors, actions, resources, relationships, and context into Cedar requests
- Cedar evaluates policy
- `volt-authz` maps Cedar decisions back into Volt-owned decision types

## Why This Decision Was Made

Cedar is the best fit for Volt's current architecture because it is:

- embedded and Rust-native enough for a single-node application
- explicitly shaped around application authorization
- strong at ABAC-style rules with entities and context
- compatible with a typed adapter boundary instead of forcing stringly permission checks across the codebase
- a better day-0 fit than growing imperative logic first and trying to clean it up later

This is a deliberate choice to make authorization declarative from the beginning rather than postponing policy structure until after access checks have already spread through services and resolvers.

## Options Evaluated

### Cedar

Sources:

- [Cedar reference guide](https://docs.cedarpolicy.com/)
- [cedar-policy repository](https://github.com/cedar-policy/cedar)
- [cedar-policy docs.rs](https://docs.rs/cedar-policy)

Pros:

- purpose-built for authorization
- supports RBAC and ABAC-style modeling naturally
- embedded and well aligned with Volt's single-node architecture
- encourages separation between application logic and policy logic
- strong fit for a typed adapter model in Rust

Cons:

- it is a policy engine, not a full auth framework
- Volt still must build actor/resource/context mapping and entity hydration
- Volt still owns relationship modeling and persistence

Decision:

- accepted

### Casbin-RS

Sources:

- [Apache Casbin overview](https://casbin.apache.org/docs/overview/)
- [casbin-rs repository](https://github.com/apache/casbin-rs)

Pros:

- mature authorization library
- supports RBAC, ABAC, and domains
- good enforcement-oriented ergonomics

Cons:

- generic subject/object/action style can push the codebase toward string identifiers
- not as naturally aligned with Volt's typed domain/resource model as Cedar
- easier to let the policy model leak into application code

Decision:

- rejected as the default day-0 choice
- remains a credible alternative if Cedar proves operationally awkward in practice

### OPA + Regorous

Sources:

- [OPA docs](https://www.openpolicyagent.org/docs)
- [Regorous docs.rs](https://docs.rs/regorus/latest/regorus/)

Pros:

- very powerful general policy-as-code model
- good choice if Rego is a deliberate platform standard
- useful beyond authorization alone

Cons:

- broader than Volt's immediate need, which is application authorization
- the official OPA embedding story is not Rust-native in the same way Cedar is
- Regorous currently describes itself as mostly compliant and not yet supporting all builtins
- more natural drift toward JSON-shaped policy inputs rather than typed application boundaries

Decision:

- rejected as the default day-0 choice
- worth revisiting only if Volt deliberately standardizes on Rego for broader policy use cases

### OpenFGA

Sources:

- [OpenFGA introduction](https://openfga.dev/docs/fga)
- [OpenFGA ABAC modeling](https://openfga.dev/docs/best-practices/modeling-abac)

Pros:

- excellent ReBAC story
- strong answer for distributed systems with rich sharing and relationship graphs

Cons:

- adds separate service and operational complexity
- too heavy for Volt's single-node default architecture
- not the right default burden for a homelab-oriented app

Decision:

- rejected for day 0
- may be reconsidered only if Volt becomes significantly more distributed or collaboration-heavy

### Oso

Sources:

- [Oso Rust docs](https://docs.rs/oso/latest/oso/)
- [Oso Rust guide](https://docs.oso.dev/rust/)

Pros:

- attractive declarative model
- good conceptual ergonomics

Cons:

- the current Rust docs state the Rust library is still in earlier development relative to Oso's other language support

Decision:

- rejected for day 0

## Consequences

### Positive Consequences

- Volt gets a declarative authorization core from the beginning
- policy logic can stay centralized and testable
- GraphQL can use coarse guards while the real enforcement remains in one policy service
- scoped library and device access can be modeled without inventing ad hoc per-resolver logic
- future contributors and agents get one clear place to put authorization behavior

### Negative Consequences

- we must build and maintain a typed Cedar adapter layer
- we must model Cedar entities, actions, resources, and context deliberately
- policy files become a first-class artifact that needs review, tests, and versioning
- some authorization decisions will require careful entity hydration and context construction

## Implementation Notes

This decision implies the following structure:

1. `volt-auth`
   - sessions
   - refresh tokens
   - optional access token issuance
   - actor context building

2. `volt-authz`
   - typed actions
   - typed resources
   - typed entitlements
   - Cedar request mapping
   - Cedar decision mapping
   - GraphQL guard helpers

3. GraphQL
   - `async-graphql` guards for coarse field/subscription gating
   - all object-level decisions still go through `volt-authz`

4. Policy assets
   - Cedar policies live in-repo and are versioned
   - policy changes are reviewed like code changes

## Follow-On Guidance

The current authoritative operating document for this decision is:

- [Volt Auth and Authorization Model](../security/AUTHORIZATION_MODEL.md)

That document should describe how Volt auth works now.

This ADR should hold:

- why the framework choice was made
- what alternatives were evaluated
- what tradeoffs we accepted
