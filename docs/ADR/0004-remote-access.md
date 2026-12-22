# ADR 0004: Remote access is optional

- Status: Accepted
- Date: 2026-12-22

## Context

Some people want to watch away from home. Opening a server to the internet has risks, and not everyone needs it or can do it with their internet provider.

## Decision

A server is for the home network only until its owner turns on remote access. The owner can choose a private network such as Tailscale, a public address with a free Let's Encrypt certificate, their own certificate, or their own reverse proxy.

## Consequences

- Nothing is opened to the internet by default.
- VOLT doesn't run a relay service, so a public address needs an open port or a proxy.
- VOLT has to obtain and renew certificates, and has to tell visitors at home from visitors away, also behind a proxy.

## Where to see it

- `server/crates/volt-server-core/src/remote_access`
- [Watch away from home](../../README.md#watch-away-from-home)
- [How VOLT protects a server](../security/README.md#at-home-and-away-from-home)
