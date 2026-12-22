# ADR 0008: Requests for films and shows are a plugin

- Status: Accepted
- Date: 2026-12-22

## Context

VOLT once had built-in requests for films and shows, linked to Radarr and Sonarr. Those are services outside VOLT.

## Decision

Requests are not part of the server. They are an external plugin that an owner can install.

## Consequences

- The server has no code for requests or the services behind them.
- The plugin system must be able to do what such a plugin needs: pages, storage, title lookups, notifications and calls to other services.
- The plugin itself is not in this repository.

## Where to see it

- [Making a plugin for VOLT](../plugins/README.md)
- The commit "Install plugins from a zip, and keep requests out of VOLT"
