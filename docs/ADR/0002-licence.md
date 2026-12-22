# ADR 0002: VOLT's own code is under MIT or Apache-2.0

- Status: Accepted
- Date: 2026-12-22

## Context

People need to know what they may do with the code, and packages need a clear licence. The two licences are a common pair for Rust projects.

## Decision

VOLT's own code is licensed under the MIT License or the Apache License 2.0. Whoever uses it chooses which one.

## Consequences

- Every package carries both licence files.
- Code and libraries that VOLT includes must have licences that allow this. Their notices are collected in `THIRD-PARTY-NOTICES.txt`.
- Programs under other licences, such as FFmpeg, stay separate programs. See [ADR 0006](0006-ship-ffmpeg.md).

## Where to see it

- `LICENSE-MIT` and `LICENSE-APACHE`
- `license` in `Cargo.toml`
- `packaging/licenses/components.json`
