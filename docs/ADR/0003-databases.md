# ADR 0003: SQLite by default, PostgreSQL supported

- Status: Accepted
- Date: 2026-12-22

## Context

Most servers run on one computer at home, where nobody wants to look after a database server. Some owners already run PostgreSQL and prefer it.

## Decision

VOLT keeps its data in a SQLite file unless told otherwise. PostgreSQL is supported and is chosen with `VOLT_DB_URL`.

## Consequences

- A new server needs no database setup.
- Database code and migrations must work on both. The server tests run against both on every pull request.
- VOLT's own backups work for SQLite only. Owners who use PostgreSQL back up with PostgreSQL's tools.

## Where to see it

- `server/crates/volt-server-core/src/persistence`
- The **Server** job in `.github/workflows/tests.yml`
- `server/crates/volt-server-core/src/backups/service.rs`
