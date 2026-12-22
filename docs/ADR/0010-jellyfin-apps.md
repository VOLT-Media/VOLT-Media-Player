# ADR 0010: Jellyfin apps work through compatible routes

- Status: Accepted
- Date: 2026-12-22

## Context

Many good apps exist for Jellyfin, on devices that VOLT has no app for.

## Decision

VOLT's server answers the addresses that those apps use, next to its own GraphQL API. VOLT's own apps use GraphQL.

## Consequences

- People can keep using an app they know.
- The routes cover what apps need, not all of Jellyfin's API.
- These apps can't ask for device approval, so the routes rely on the person's sign-in. See [Jellyfin apps](../security/README.md#jellyfin-apps).

## Where to see it

- `server/crates/volt-server-api/src/jellyfin_compat_routes.rs`
- [Jellyfin-compatible routes](../api/README.md#jellyfin-compatible-routes)
