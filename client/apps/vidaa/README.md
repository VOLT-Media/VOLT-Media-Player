# Volt for VIDAA

This is a hosted HTML5 TV application, sharing Volt's player, authentication,
recommendations, profile limits and playback APIs. It is not an Android APK.
`build.mjs` packages the current player with JavaScript targeted to Chrome 77,
plus an optional remote-friendly server-address launcher. TV presentation follows
the actual VIDAA/Hisense user agent; opening it on a desktop does not force TV UI.

Chrome 77 is a **JavaScript compilation target, not a runtime compatibility
claim**. The current Rust module also needs mutable globals, saturating float
conversion, bulk memory, sign extension, reference types and multiple results.
Small WebAssembly proposal probes check those features before starting the
player, and show an update/use-another-device message on unsupported engines.
The full client is not downloaded or compiled twice for these checks. The exact
compiled module requirements are recorded in `deployment.json`.

Run `cargo xtask web build`, then
`node client/apps/vidaa/build.mjs --output .tmp/vidaa-build-001` from the repo root.
The output folder must be new. Deploy its `player/` contents at `/player/` on your
Volt server (or a same-origin reverse proxy that also forwards Volt's API, event
and stream routes). The launch URL is `https://your-volt-server/player/`.
This preserves first-party authentication and serves artwork/media from Volt.

`launcher/` is optional for a hosted server chooser. It navigates to the entered
server's player; VIDAA partner configuration must permit that destination. No
passwords, tokens or library data are stored by the launcher. A local connection
must use the server's LAN IP or hostname, never the TV's localhost.

The bundled `deployment.json` describes this package for operators. It is not an
official VIDAA store manifest. Store listing, authorized development deployment,
launch-domain policy and current certification details require VIDAA partner
access. We do not bypass store or firmware restrictions.

Research: the [user-provided VIDAA guide](https://www.scribd.com/document/825727528/WebApp-Development-Guide-for-VIDAA)
describes hosted HTML5 apps, limited TV resources, real-device user-agent markers,
and remote navigation. It dates to 2020; it does not establish compatibility with
every present TV. [VIDAA's terms](https://www.vidaa.com/terms-and-conditions/)
describe access granted to authorized developers through its partner portal.

Before release on each supported model: check startup/WebAssembly, sign-in and
PIN unlock, D-pad focus and Back, season selection, search, parental limits,
direct play/HLS, pause/seek/resume, subtitle/audio selection, disconnect/retry and
memory after sustained browsing. Server settings must be inaccessible. Test real
display/audio output separately. Desktop browser tests are not TV certification.
