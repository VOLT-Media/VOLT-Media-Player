# Contributing to VOLT

This page is for people who want to change VOLT's code, texts or documentation. It covers building, testing and the few rules that are easy to miss.

To report a security problem, follow the [security policy](SECURITY.md) instead of opening an issue.

## What you need

| Tool | Used for |
| --- | --- |
| Rust, through `rustup` | The server and the shared client core. `rust-toolchain.toml` sets the version, and `rustup toolchain install` installs it. |
| Node.js 22 | The web player, server admin and the TV apps |
| [wasm-pack](https://github.com/drager/wasm-pack) | The part of the web player that is written in Rust |
| FFmpeg and FFprobe on your `PATH` | Reading and converting media, also in the server tests |
| [cargo-nextest](https://nexte.st/) | Running the server tests the way the checks do |
| Python 3.10 or newer | Kodi add-ons and the scripts in `tools` |

The native apps need their own tools, such as Android Studio, Xcode or the .NET SDK. Their folders under `client/apps` have a README where there is more to know.

## Build and run

From the repository root:

```sh
cargo xtask setup
cargo xtask serve
```

The first command installs the search engine and builds the web player and server admin. The second starts the server on <http://127.0.0.1:7070>. [Set up your VOLT server](docs/setup-guide.md) explains the first steps after that.

| Command | What it does |
| --- | --- |
| `cargo xtask web build` | Builds the player and server admin into `resources/web`. Run it again after changing them. |
| `cargo xtask check` | Checks that the Rust code compiles. |
| `cargo xtask licenses` | Writes the list of other people's software to `THIRD-PARTY-NOTICES.txt`. |
| `cargo xtask --help` | Lists all commands. |

Don't use `cargo xtask fmt` or `cargo xtask dev`. They format every Rust file, and much of the code isn't formatted that way.

## Test

Every pull request runs `.github/workflows/tests.yml`. Run the parts that belong to your change:

| Part | Folder | Commands |
| --- | --- | --- |
| Server | the root | `cargo nextest run --workspace --locked` |
| Web player | `client/apps/web` | `npm ci`, `npm run build:wasm -- --no-opt`, `npx tsc --noEmit -p .`, `npm test` |
| Server admin | `client/apps/server-web` | `npm ci`, `npx tsc --noEmit -p .`, `npm test` |
| Kodi add-ons | `plugins/kodi` | `python -m unittest discover -v` |
| Samsung, LG and VIDAA | `client/apps/tv-launcher` | `npm ci`, `npm test` |
| Roku | `client/apps/tv/roku` | `npm ci`, `npm run check` |
| Documentation links | the root | `python3 tools/check-doc-links.py` |

- The server tests use SQLite. To run them on PostgreSQL as well, set `VOLT_TEST_POSTGRES_URL` to a test server's address. Without it the PostgreSQL tests are skipped.
- The browser test starts a real server. Run `cargo xtask web build` and `cargo build --locked --package volt`. Then, in `client/apps/web`, run `npx playwright install --with-deps chromium` once, and `npm run test:e2e` with `VOLT_E2E_SERVER_BINARY` set to the server you built.
- Native apps are tested by `native-apps.yml` and `apple-tv.yml`. Release packages are built by `release.yml`. See [Releasing VOLT](docs/release/README.md).

## Where things are

| Folder | What is in it |
| --- | --- |
| `server/app/volt` | The server program and its command line |
| `server/crates/volt-server-core` | What the server does: libraries, people, playback, remote access, backups |
| `server/crates/volt-server-api` | GraphQL, media addresses and the Jellyfin-compatible routes |
| `server/crates/volt-plugin-api`, `volt-plugin-host` | The plugin system |
| `shared/crates` | Types that the server and the apps share, and help for tests |
| `client/core`, `client/bindings` | The shared client core and its connections to each platform |
| `client/packages/web-foundation`, `web-ui` | Code, translations and controls that the player and server admin share |
| `client/apps/web` | The web player |
| `client/apps/server-web` | Server admin |
| `client/apps/...` | Desktop, phone and TV apps |
| `plugins/kodi` | The runtime for Kodi add-ons |
| `packaging`, `tools`, `xtask` | Installers, helper scripts and build commands |
| `docs` | Documentation |

## Rules that are easy to miss

### Line endings

The repository has files with Windows line endings and files with Unix ones, and Git doesn't convert them.

- Keep the line endings a file already has. For a new file, use the same as the files next to it.
- Shell scripts always use Unix line endings.
- Don't reformat whole files or change their line endings along the way. Look at `git diff --stat` before you commit: a small change shouldn't show up as a rewritten file.

### Text in the web apps

Every text that people see in the player or server admin goes through the translation helpers: `t`, `msg` and `plural` from `@volt/web-foundation`, and `rich` from `@volt/web-ui`. The English text in the code is the key, so a new text works before it is translated. [VOLT in other languages](client/packages/web-foundation/translations/README.md) has the rules and the commands.

### Buttons, fields and other controls

`client/packages/web-ui/src/controls.css` is the one place that says how shared controls look. The styles of a page only set its layout. If a control should look different, change it there, so that every page follows.

### Database migrations

Migrations are in `server/crates/volt-server-core/src/persistence/db/migrations`. Their numbers have no gaps.

1. Add a file with the next number. If SQLite and PostgreSQL need different SQL, add one file for each, ending in `.sqlite.sql` and `.postgres.sql`.
2. List it in `migration_manifest.toml`, one folder up.
3. Raise `CURRENT_MIGRATION_VERSION` in `server/crates/volt-server-core/src/persistence/migrations.rs`.

A gap or a missing entry is an error. If another pull request took the same number first, renumber yours. Don't change a migration that is already on `main`.

### Other people's software

The checks look for new Rust crates and web packages by themselves. A program that VOLT bundles in another way has to be listed in `packaging/licenses/components.json`. See [Licences and notices](docs/release/README.md#licences-and-notices).

## Pull requests

- Keep each pull request to one subject, and say what changes for the people who use VOLT.
- Add a test when you fix a fault or add a feature.
- Add a line to [the changelog](CHANGELOG.md) if people will notice the change.
- Record decisions that are hard to reverse as an [ADR](docs/ADR/README.md).
- Never commit passwords, tokens or your own media.

## Licence

VOLT's code is licensed under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), whichever the user prefers. Only contribute code that can be shared under both.
