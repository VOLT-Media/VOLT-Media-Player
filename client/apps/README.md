# Volt clients

The native players load the connected server's `/player/` bundle. Changes to the React interface ship with the server. Sign in again on first launch to establish a session in the new host. Media decoding, fullscreen, remote control, and background playback depend on the host's web engine.

| Target | Host | Build or launch |
| --- | --- | --- |
| Browser | Web player and Rust WASM binding | [Web instructions](web/README.md) |
| Windows | WebView2 embedded in the Volt Windows app | [Windows instructions](windows-web/README.md) |
| Android phone and TV | Android System WebView | From the repository root, run `./tools/package-platforms.ps1 -Target AndroidMobile,AndroidTV` |
| Samsung TV | Tizen web app | [Samsung instructions](tizen/README.md) |
| LG TV | webOS web app | [LG instructions](webos/README.md) |
| VIDAA (Hisense) TV | Hosted web app | [VIDAA instructions](vidaa/README.md) |
| macOS and iOS | WKWebView | [Apple instructions](apple-web/README.md) |
| Linux desktop | GTK 3 and WebKitGTK 4.1 | With Python 3, PyGObject, and both GI typelibs installed, run `python3 client/apps/linux-web/volt.py`. Press Ctrl+L to change servers. |

The administrator interface lives in `server-web/` and is served at `/admin/`.
