# ADR 0001: Authorization framework

- Status: Accepted
- Date: 2026-04-11

## Context

VOLT needs more than a check for administrators. Access depends on roles, single permissions, libraries, age limits, sessions, devices and where a person connects from. If each part of the server wrote its own checks, they would drift apart.

## Decision

VOLT uses [Cedar](https://www.cedarpolicy.com/) as an embedded policy engine. The rules are written as policies. The rest of the server doesn't call Cedar: it asks VOLT's own `authz` service, which turns VOLT's users, actions and resources into Cedar requests. That service is the place where permissions are decided.

## Consequences

- The rules can be read in one place, and run inside the server without another service.
- Checks in GraphQL are a first filter. They don't replace the `authz` service.
- A new kind of action needs a change in both the service and the policies.

## Other options

Casbin-RS, Open Policy Agent with Regorous, and OpenFGA were considered. Cedar fitted best because it is made for application permissions and can run inside a single Rust program.

This page is a shorter version of the original record, which was removed from the repository in December 2026.

## Where to see it

- `server/crates/volt-server-core/src/authz/service.rs`
- `server/crates/volt-server-core/src/authz/policies/default.cedar`
- `cedar-policy` in `Cargo.toml`
