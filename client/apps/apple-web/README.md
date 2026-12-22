# Volt for iOS and macOS

Volt opens your server’s `/player/` in a native WebKit window. Enter your server’s HTTP or HTTPS address when you first open the app. Include the port if your server uses a custom one, for example `http://volt.example.com:7070`. Sign in on the Volt page. The app remembers the address and keeps the web session in WebKit’s persistent website data store. Use the Server button to switch connections.

The configured server must serve Volt’s web player. When prompted by iOS, allow local network access to connect to a server on your LAN. HTTPS uses the system trust store.

Movies and episodes play in AVPlayer beneath the page (`NativeVideo.swift`), so they continue in the background and show controls on the lock screen, in Control Center and on media keys. AVPlayer opens MP4 and MOV files directly; the server streams everything else as HLS. Live TV and music play in the page.

On iPhone and iPad, titles can be downloaded and watched without the server. `Downloads.swift` keeps the list, `Downloader.swift` fetches the files through the system's background session, and `DownloadsView.swift` holds the Downloads screen and its player. iOS decides when to continue a download while the app is closed, so preparing a new file on the server and then fetching it can take longer than with the app open.

Alerts (`Alerts.swift`) come from the server itself: the app asks it for news at launch, every 15 minutes while it runs, and on iPhone and iPad whenever the system grants a background refresh. No Apple push certificate is involved. Over plain HTTP this works for IP addresses, single-word names, `.local`, `.lan`, `.home.arpa` and `.internal`; a server with another name needs HTTPS for alerts.

## Build on macOS

Use Xcode 16 or later. Open `Volt.xcodeproj`, select the Volt scheme, and choose an iPhone simulator or My Mac. The deployment targets are iOS 16 and macOS 13.

From the repository root:

```sh
xcodebuild -project client/apps/apple-web/Volt.xcodeproj -scheme Volt \
  -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project client/apps/apple-web/Volt.xcodeproj -scheme Volt \
  -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO build
```

Run the unit tests with `xcodebuild test` and the same project, scheme and macOS destination. `tools/native-smoke/apple.sh <output folder>` runs them and then launches the app on the Mac and on iPhone and iPad simulators.

From a standalone source archive, either open the project in Xcode or replace `client/apps/apple-web/Volt.xcodeproj` in those commands with the path to the extracted project. For an iPhone or distribution build, select your signing team under Signing & Capabilities.
