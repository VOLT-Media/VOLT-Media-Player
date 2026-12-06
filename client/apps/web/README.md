# Web App

Browser shell for the shared Rust client core.

The browse shell uses a horizontal header, featured title, artwork shelves, and
adaptive previews on pointer hover or keyboard focus. Touch shelves retain stable
card widths. Reduced-motion preferences are respected.

## Verification

Run `npm exec tsc -- --noEmit`, `npm test -- --run`, and `npm exec vite -- build`
from this directory.

For the real-server playback test, first run `cargo xtask setup` at the repository
root. Set `VOLT_MEDIA_FFMPEG_PATH` and `VOLT_MEDIA_FFPROBE_PATH` when the tools are
not on PATH, then run `npm exec playwright -- install chromium` followed by
`npm exec playwright -- test`. The test resets only `.tmp/e2e/first-transcoded-movie`,
creates synthetic media and an isolated owner, adds a library through the popup,
and verifies automatic ingestion five folders deep. It also checks transcoded
playback, seeking, stopping, resuming, watch history, local/remote upload lines,
a later file addition without manual jobs, and phone-width player/admin layouts.

`VOLT_E2E_SERVER_BINARY` can point to an already-built Volt executable; otherwise
the runner starts the server with Cargo. Test artifacts live in `test-results/`.
