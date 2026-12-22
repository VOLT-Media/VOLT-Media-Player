# Volt clients

The native players load the connected server's `/player/` bundle, except on Apple TV and Roku, which have screens of their own. Changes to the React interface ship with the server. Sign in again on first launch to establish a session in the new host. The Android, iPhone, iPad and Mac apps play movies and episodes in a native player beneath the page; elsewhere, and for live TV, decoding and fullscreen depend on the host's web engine.

The page drives a native player through `window.VoltNativeVideo` (`web/src/native-video.ts`). Phones and Apple devices also report features there, and `web/src/native-host.ts` then routes `navigator.mediaSession`, fullscreen, picture in picture and volume to the app. Page code should use those standard APIs and needs no checks for the host.

The Android phone, iPhone and iPad apps also keep titles on the device. The page asks the server for them and hands them over through `window.VoltDownloads` (`web/src/downloads.ts`). The app fetches the files, also while it is closed, and has its own Downloads screen and player, because the page can't open without the server. What was watched stays with the app until the page has passed it on (`syncDownloads`). Without `window.VoltDownloads` the page shows no download buttons.

| Target | Host | Build or launch |
| --- | --- | --- |
| Browser | Web player and Rust WASM binding | [Web instructions](web/README.md) |
| Windows | WebView2 embedded in the Volt Windows app | [Windows instructions](windows-web/README.md) |
| Android phone and TV | Android System WebView with ExoPlayer | From the repository root, run `./tools/package-platforms.ps1 -Target AndroidMobile,AndroidTV` |
| Samsung TV | Tizen web app | [Samsung instructions](tizen/README.md) |
| LG TV | webOS web app | [LG instructions](webos/README.md) |
| VIDAA (Hisense) TV | Hosted web app | [VIDAA instructions](vidaa/README.md) |
| macOS and iOS | WKWebView with AVPlayer | [Apple instructions](apple-web/README.md) |
| Apple TV | Native SwiftUI screens with AVPlayer, as Apple TV has no web view | [Apple TV instructions](tv/appletv/README.md) |
| Roku | SceneGraph screens with Roku's own player, as Roku has no web view | [Roku instructions](tv/roku/README.md) |
| Linux desktop | GTK 3 and WebKitGTK 4.1 | With Python 3, PyGObject, and both GI typelibs installed, run `python3 client/apps/linux-web/volt.py`. Press Ctrl+L to change servers. |

The administrator interface lives in `server-web/` and is served at `/admin/`.
