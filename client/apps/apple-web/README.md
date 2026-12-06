# Volt for iOS and macOS

Volt opens your server’s `/player/` in a native WebKit window. Enter your server’s HTTP or HTTPS address when you first open the app. Include the port if your server uses a custom one, for example `http://volt.example.com:7070`. Sign in on the Volt page. The app remembers the address and keeps the web session in WebKit’s persistent website data store. Use the Server button to switch connections.

The configured server must serve Volt’s web player. When prompted by iOS, allow local network access to connect to a server on your LAN. HTTPS uses the system trust store.

## Build on macOS

Use Xcode 16 or later. Open `Volt.xcodeproj`, select the Volt scheme, and choose an iPhone simulator or My Mac. The deployment targets are iOS 16 and macOS 13.

From the repository root:

```sh
xcodebuild -project client/apps/apple-web/Volt.xcodeproj -scheme Volt \
  -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project client/apps/apple-web/Volt.xcodeproj -scheme Volt \
  -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO build
```

From a standalone source archive, either open the project in Xcode or replace `client/apps/apple-web/Volt.xcodeproj` in those commands with the path to the extracted project. For an iPhone or distribution build, select your signing team under Signing & Capabilities.
