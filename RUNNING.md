# Run Volt on Windows

Run the commands below from the repository root. Keep server data separate from
the isolated `.tmp/e2e` and `.tmp/network-qa` validation databases.

## Build

Install Rust, Node, Visual Studio Build Tools with Desktop development with C++,
the .NET 10 SDK, and Microsoft Edge WebView2 Runtime. From the repository root run:

```powershell
cargo xtask setup
cargo xtask release
./tools/package-platforms.ps1 -Target WindowsClient
```

SMG enrollment requires `VOLT_SMG_REGISTRATION_SECRET` **at build time** under the
existing provider design. It is embedded in the binary. Use local credential
handling; do not put this value in source, command history, or shared logs.

## Start

Set the paths to your FFmpeg and FFprobe executables if they are not bundled or on PATH.

```powershell
$env:VOLT_MEDIA_FFMPEG_PATH = 'C:\Tools\FFmpeg\bin\ffmpeg.exe'
$env:VOLT_MEDIA_FFPROBE_PATH = 'C:\Tools\FFmpeg\bin\ffprobe.exe'
$env:VOLT_SMG_BASE_URL = 'https://smg.scryer.media'
./target/release/volt.exe serve --listen 127.0.0.1:7070
```

Open `http://127.0.0.1:7070/player/` for the browser player or
`http://127.0.0.1:7070/admin/` for server administration. Launch
`Volt.exe` from the generated Windows client package and connect to the same server.

## Repeat validation

- Rust: `cargo test --workspace --all-targets --no-fail-fast`.
- Browser: follow `client/apps/web/README.md` for unit, type, build, and real playback tests.
- Admin: `npm test -- --run` from `client/apps/server-web`.

On a memory-constrained Windows machine, set `CARGO_BUILD_JOBS=1`,
`CARGO_PROFILE_TEST_DEBUG=0`, and `CARGO_PROFILE_TEST_INCREMENTAL=false` before
the Rust tests to avoid generating very large PDB files for each test binary.

## SMG metadata

Set `VOLT_SMG_BASE_URL` on the server process. Fresh enrollment requires the
registration secret when compiling; an already enrolled database reuses its saved
key even when a subsequent local build omits that secret. Volt identifies itself as `volt-stable` and
uses its actual package version. Enrollment uses an ML-DSA-65 challenge/proof
exchange and subsequent requests use `X-Volt-Auth-Version: pqsig-v2`.

Database migration 32 adds PQ enrollment state while retaining the installation
identity and existing library data. Migration 33 adds an owner/availability index
for fast catalogue lookups as libraries grow. The persisted key is reused after restart;
do not reset the database to retry registration. Errors and registration
backoff are recorded in `metadata_provider_state` without the secret.

Startup logs one line with the provider state (`unconfigured`,
`registration_secret_missing`, `not_enrolled`, `enrolled`, `enrollment_failed`);
anything other than `enrolled`/`not_enrolled` is a warning. The admin
**Operations** page shows the same state in its Health panel (GraphQL
`metadataProviderStatus`, operations-read only). When SMG is unavailable, newly
probed titles still enter the library with filename-derived metadata; the next
`library.hydrate_metadata` pass (at startup and every six hours) retries SMG for
them, so after fixing configuration a restart re-hydrates existing items.

To process queued files from the command line, use the same data-path and SMG
environment variables as the running server:

```powershell
./target/release/volt.exe library probe --limit 64
./target/release/volt.exe library resolve-metadata --limit 64
```

These commands process pending entries. Normal server operation does not require
manual scan, probe, or metadata commands.

### Background hydration and artwork

`library.hydrate_metadata` queues eligible enabled-library items at startup and
every six hours. Metadata resolution persists normalized title data in Volt's
SQL database. Browsing and playback read that stored data; they do not issue live
SMG detail queries. Provider search and background hydration are server-side.

During hydration, Volt downloads SMG's `artworks` entries with kind `background`
and the title's poster, encodes them as WebP (landscape up to 1920 pixels wide,
poster up to 600), and publishes an immutable bundle under the database folder's
`artwork` directory. `/artwork/cache/<hash>/background.webp` serves landscape
imagery and `/artwork/cache/<hash>/poster.webp` serves portrait imagery. Keep this
folder with the database when moving the server. Cached images remain available
without an SMG connection. Failed downloads retain previously saved artwork and
are retried during a later hydration pass.

Series prefer TVDB `background` artwork; movies prefer TMDB `background`
artwork, with another supplied background used when the preferred source is
absent. Portrait artwork is never selected for a landscape slot. Individual
episode stills are encoded up to 960 pixels wide; supplied transparent title
logos are encoded up to 800 pixels wide. These use local `image.webp` URLs.

Each title's artwork bundle also stores `presentation.json`: provider ratings,
their arithmetic mean on a 0–10 scale, year, genres, certification, optional logo
and episode-image references. UK certification is preferred, then US. Quality,
HDR, Dolby Vision and Atmos badges come from probed media properties, and only
appear when those properties identify the feature. Keep the complete artwork
directory with the database; no presentation file is exposed as a public route.

Player reads batch episode sources, external references, bookmarks and saved
user state within each request. The browser reuses recent catalogue reads for
up to 30 seconds, clearing them on authentication, library and user-state
changes. These caches do not make SMG requests or share user state across users.

### Automatic library ingestion

Title wordmarks are selected dynamically during server-side hydration. Volt
requests each artwork's language, width and height from SMG. It requires the
configured language, a wordmark belonging to the matched title, and decoded
pixels with usable landscape dimensions and real transparency. TVDB icons are
excluded even if SMG labels them `clearlogo`; genuine `/clearlogo/` paths can be
used when their kind is `unknown`. Unknown language never implies English.

Candidates are ranked by resolution. Volt checks up to eight eligible images,
tries the next if decoding or validation fails, trims transparent padding and
encodes a local WebP. Decoded content must be at least 320 x 60 pixels with an
aspect ratio of 1.5–12, at least 10% transparent canvas pixels and at least 3%
transparent pixels within its content bounds. Opaque pictures with transparent
outer padding do not qualify. There are no title-specific approvals or rules.

Selections carry a validation version, language, title/year, source URL and
pixel-quality evidence in local presentation data. Old unvalidated selections
are ignored, and an unsuccessful refresh clears any former logo. Missing,
foreign-language or unsuitable artwork uses the normal text heading. Client
browsing does not contact SMG or the original image provider.

Add a library using **Libraries → Add library** in the admin popup. Select the
content type, name it, and enter its absolute folder path on the server.

A recursive monitor checks enabled roots every two seconds, waits for a stable
snapshot to avoid immediately probing files still being copied, then schedules
the existing durable ingest jobs. Probing, seek/subtitle artifacts, and metadata
resolution follow automatically. Larger queues continue through successive
batches. A five-minute reconciliation scan also runs while the server is up.
Symlink cycle detection is retained; there is no three-level nesting limit.

### Streaming analytics

**Overview** shows active viewers, recent watch sessions, devices/platforms, and
a teal local / rose remote upload graph. Upload rates are one-minute averages of
HTTP response body bytes actually consumed, persisted by the metrics collector.
The graph includes all Volt HTTP traffic, not only video, and starts collecting
when this server version runs. It does not reconstruct older upload samples.

Local traffic uses the socket peer's loopback/private/link-local IP range;
public peer addresses count as remote. Forwarded headers are not trusted. A
local reverse proxy therefore counts as local until a trusted-proxy policy is
implemented. Viewing history is limited to the latest 200 sessions and requires
operations-read permission; active viewers require a recent playback heartbeat.
