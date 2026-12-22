# ADR 0006: FFmpeg comes with the Windows and Mac servers

- Status: Accepted
- Date: 2026-12-22

## Context

VOLT can't read or convert media without FFmpeg. Installing it by hand is a hard first step on Windows and macOS. The FFmpeg builds that VOLT needs are under the GPL, and VOLT's own code is not.

## Decision

The Windows and Mac server downloads include FFmpeg as a separate program next to VOLT, with its licence and a link to its source code. The version is pinned and its checksum is verified.

## Consequences

- A new server works without another download.
- VOLT starts FFmpeg as a program of its own and doesn't link its code.
- Builds with parts that may not be passed on are refused.
- VOLT has to keep the pinned version up to date.
- The Docker image uses the FFmpeg package of its Linux distribution instead.

## Where to see it

- `tools/media-tools/pin.json` and `tools/fetch-media-tools.py`
- `packaging/licenses/components.json`
- [Licences and notices](../release/README.md#licences-and-notices)
