# VOLT for Apple TV

A native app for tvOS 17 and later. Apple TV has no web view, so unlike VOLT's other apps this one draws its own screens and talks to the server's GraphQL API directly.

It is not in the App Store. Until it is, build it yourself with a Mac.

## Put it on your Apple TV

You need a Mac with Xcode 16 or later and an Apple account. With a free account, the app stops opening after 7 days and has to be installed again.

1. On the Apple TV, open **Settings → Remotes and Devices → Remote App and Devices**.
2. In Xcode, open `VoltTV.xcodeproj`, then **Window → Devices and Simulators**, and pair the Apple TV.
3. Select the **VoltTV** target, then **Signing & Capabilities**, and choose your team. If Xcode says the bundle identifier is taken, change it.
4. Choose your Apple TV as the destination and select **Run**.

The app asks for your server's address, such as `192.168.1.20`. Then scan the code with a phone that is signed in to VOLT, or use your password. Plain HTTP works only for addresses in your home network or on a VPN such as Tailscale. Anything else needs `https://`.

## The remote

| Press | What happens |
| --- | --- |
| OK, or Play/Pause, on a title | Plays it from where you left it. A show plays its next episode. |
| Hold OK on a title | Opens its details. On an episode, opens a menu. |
| Left or right while playing | Jumps 10 seconds. |
| Down while playing | Opens the information and chapters. |
| Channel up or down, on a remote that has them | Changes the channel. |
| Back | Returns to the card you came from. |

Subtitles, audio and picture quality are buttons beside the playback bar.

## What it doesn't do yet

- Music and recordings
- Watching together, or being controlled from a phone
- Preview pictures while seeking
- Rows on the Apple TV Home Screen
- Sorting and filtering a library

## The code

| Folder | Contents |
| --- | --- |
| `VoltTV/Core` | The server's API, playback rules and subtitles, without any screen. Builds on every platform. |
| `VoltTV/App`, `Screens`, `Player` | The app itself. |
| `CoreTests` | Tests of `Core`. |
| `UITests` | Uses the app with a remote in a simulator. |

`ServerAddress.swift`, `NativeProfile.swift`, `Theme.swift` (colours, corners and the title font) and that font are shared with [the iPhone and Mac app](../../apple-web/README.md). Xcode picks up new files in `VoltTV` by itself.

All GraphQL requests are in `VoltTV/Core/Queries.swift`. The server's own tests check them against its schema and against what a TV may ask for, so a change on either side that breaks the other fails there.

## Test it

On a Mac with FFmpeg, after `cargo build -p volt` in the repository:

```sh
client/apps/tv/appletv/tools/test.sh target/debug/volt /tmp/apple-tv
```

This starts a real server with a small library, and runs all the tests against it. `ONLY=testSearch` before the command runs one remote test. On Linux, start `tools/test_server.py` and run `VOLT_TEST_SERVER=http://127.0.0.1:7199 swift test` in this folder for the tests without a screen.
