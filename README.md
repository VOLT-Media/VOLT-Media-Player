# Volt

Volt is a Rust-first media system with one authoritative server product and one shared client core.

This repository is intentionally scaffolded around the rules in [ARCHITECTURE.md](ARCHITECTURE.md) and [SCAFFOLD.md](SCAFFOLD.md).

## Local Setup

Prerequisites: Rust via `rustup` (the pinned toolchain installs itself), Node.js with npm, and
ffmpeg on `PATH`. On Windows, also install the Visual Studio Build Tools with the
"Desktop development with C++" workload.

From the repository root:

```sh
cargo xtask setup
cargo xtask serve
```

`setup` downloads the pinned Meilisearch binary and builds the player and admin web bundles
(installing npm dependencies on first run). The server listens on `http://127.0.0.1:7070`, with
the player at `/player/` and the admin UI at `/admin/`. Run `serve` from the repository root.

## Native players

The desktop, phone, and Android TV players load the same interface served at `/player/`. See the [platform build and launch instructions](client/apps/README.md).

## Developer Tasks

Common workspace automation lives in `xtask`.

Examples:

- `cargo xtask dev`
- `cargo xtask check --all-targets`
- `cargo xtask serve`
- `cargo xtask release`
