# Volt Agent Notes

- Use `rtk` for command execution unless a repo-specific instruction explicitly says otherwise.
- When a repository provides a release script, use that release script instead of ad-hoc build or release commands.
- Prefer modern local tools when appropriate:
  - `rg` instead of `grep`
  - `fd` instead of `find`
  - `sd` instead of simple `sed` replacements
  - `ast-grep` for structural search/replace
  - `bat` when a formatted file preview is helpful

## Supporting Codebase Research

- When asked about Sonarr or Radarr code, use the local checkouts in:
  - `~/dev/supporting-codebases/Sonarr`
  - `~/dev/supporting-codebases/Radarr`
- Before analyzing or answering code questions about Sonarr or Radarr, run a fresh `git pull --ff-only` in the relevant repo first.

- When grounding Volt work in Jellyfin, use the local checkouts first:
  - `~/dev/supporting-codebases/jellyfin`
  - `~/dev/supporting-codebases/jellyfin-web`
- Prefer the local Jellyfin server and jellyfin-web checkouts over web search for code and API questions.

- See also: `~/.codex/RTK.md`
