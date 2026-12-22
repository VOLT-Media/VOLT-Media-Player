# ADR 0005: Windows installers are unsigned for the first release

- Status: Accepted
- Date: 2026-12-22

## Context

Signing Windows programs needs a paid certificate or signing service. Without a signature, Windows shows a warning when people install the program.

## Decision

The first release goes out without signed Windows packages. The build can already sign, so this can be turned on later without changing the packages.

## Consequences

- Windows may show "Unknown publisher" or "Windows protected your PC". The README tells people what to do.
- Pull requests sign with a throwaway certificate, which proves that every file would be signed.
- The note in the README has to go once signing is on.

## Where to see it

- `packaging/windows/sign.ps1`
- [Windows signing](../release/README.md#windows-signing)
