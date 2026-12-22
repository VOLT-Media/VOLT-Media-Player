# Architecture decision records

An architecture decision record (ADR) says what was decided for VOLT, why, and what follows from it. These pages are for people who work on the code and wonder why something is the way it is.

| ADR | Decision |
| --- | --- |
| [0001](0001-authorization-framework.md) | Authorization framework |
| [0002](0002-licence.md) | VOLT's own code is under MIT or Apache-2.0 |
| [0003](0003-databases.md) | SQLite by default, PostgreSQL supported |
| [0004](0004-remote-access.md) | Remote access is optional |
| [0005](0005-unsigned-windows-installers.md) | Windows installers are unsigned for the first release |
| [0006](0006-ship-ffmpeg.md) | FFmpeg comes with the Windows and Mac servers |
| [0007](0007-no-game-emulators.md) | Game emulators are removed for now |
| [0008](0008-requests-as-a-plugin.md) | Requests for films and shows are a plugin |
| [0009](0009-no-plex-or-jellyfin-import.md) | No import from Plex or Jellyfin for now |
| [0010](0010-jellyfin-apps.md) | Jellyfin apps work through compatible routes |

ADR 0001 is from April 2026. The project owner made the other decisions on 22 December 2026.

## Add a record

Write one when a decision is hard to reverse or will surprise people later.

1. Copy the template below to a new file with the next free number, such as `0011-short-title.md`.
2. Keep it to one page, and link to the code or files that show the decision.
3. Add it to the table above.

Don't rewrite an old record when a decision changes. Add a new one, and set the old one's status to "Replaced by ADR" with the new number.

```markdown
# ADR 0011: Title

- Status: Proposed, Accepted or Replaced by ADR 0000
- Date: YYYY-MM-DD

## Context

What is the problem, and what limits the choice?

## Decision

What was decided?

## Consequences

- What gets easier, what gets harder, and what has to be done?

## Where to see it

- Files, tests or pages that show the decision
```
