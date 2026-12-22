# ADR 0007: Game emulators are removed for now

- Status: Accepted
- Date: 2026-12-22

## Context

VOLT had a Games library with emulators that ran in the browser. Passing on emulators raises legal questions that have not been checked.

## Decision

The emulators and the Games library are removed until that check is done.

## Consequences

- The player has no Games page and can't run games.
- A Games library from an earlier version stays in the database, but VOLT doesn't scan or show it.
- Bringing the feature back needs a new decision.

## Where to see it

- `server/crates/volt-server-api/tests/retired_games_library.rs`
- The commit "Remove the game emulator and Games libraries"
