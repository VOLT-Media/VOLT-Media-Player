# VOLT for Roku

An app for Roku players and TVs with Roku OS 15.1 or later (**Settings → System → About** shows the version). Roku has no web view, so like [the Apple TV app](../appletv/README.md) this one draws its own screens and talks to the server's GraphQL API directly.

It is not in the Roku Channel Store. Until it is, you put it on the Roku yourself. It has been tested in a simulator only, so expect rough edges on a real one.

## Put it on your Roku

You need Node.js 22 and the Roku in the same network.

1. Build the package in this folder. It ends up in the folder you name, as `VOLT-Roku-<version>.zip`.

   ```sh
   npm ci
   node build.mjs --output ../roku-package
   ```

2. Turn on developer mode. On the Roku's remote, press Home three times, Up twice, then Right, Left, Right, Left, Right. Choose a password and let the Roku restart.
3. Open the address the Roku showed, such as `http://192.168.1.30`, in a browser. The username is `rokudev`.
4. Upload the zip file and select **Install**. The app opens by itself.

A Roku keeps one app that was installed this way. Installing another replaces it.

The app looks for VOLT in your home network. If it finds nothing, type the server's address, such as `192.168.1.20`. Then scan the code with a phone that is signed in to VOLT, or use your password. Plain HTTP works only for addresses in your home network or on a VPN such as Tailscale. Anything else needs `https://`.

## The remote

| Press | What happens |
| --- | --- |
| OK on a title | Opens it. In the Continue watching row, plays it. |
| Play/Pause on a title | Plays it from where you left it. A show plays its next episode. |
| `*` on a title | Opens it. On an episode, marks it as watched or unwatched. |
| Left, Right, Rewind or Fast forward while playing | Moves through the video. |
| Down while playing | Opens sound, subtitles, quality and the next episode. |
| Back | Returns to where you came from. |

## What it doesn't do yet

- Music, live TV and recordings
- Collections, playlists, and the pages of actors and directors
- Watching together, or being controlled from a phone
- Preview pictures while seeking
- Opening a title from Roku's own search, or by voice
- Sorting and filtering a library

Roku asks for some of these before it lets an app into its store.

## How videos are played

The app tells the server what this Roku and TV can play (`app/components/shared/profile.brs`). MP4 and MKV files that fit are played as they are. For anything else, the server makes a stream. Roku can't play sound and picture together in the MP4 pieces that Apple devices get, so this app gets MPEG-TS (`native_vod.rs` in the server).

VOLT draws text subtitles itself. Subtitles that are pictures are drawn into the video by the server.

## The code

| Folder | Contents |
| --- | --- |
| `app/graphql` | All requests to the server. |
| `app/components/net` | The task that sends them, and that looks for servers. |
| `app/components/shared` | Rules without a screen, such as addresses and which tracks to play. |
| `app/components/ui`, `screens`, `player` | The app itself. `Theme()` in `ui/draw.brs` has the colours and sizes. |
| `test` | Uses the app with a remote in a simulator. |
| `tools/make_assets.py` | Makes the fonts and pictures from VOLT's own. |

The server's own tests check the requests against its schema and against what a TV may ask for, so a change on either side that breaks the other fails there.

BrightScript ignores capitals: a variable named `look` hides a function named `Look`. `npm run check` finds these.

## Test it

With FFmpeg and Python 3, after `cargo build -p volt` in the repository:

```sh
npm run check
VOLT_BINARY=../../../../target/debug/volt npm test
```

This starts a real server with a small library, and uses the app in [brs-node](https://github.com/lvcabral/brs-engine), a simulator of Roku's language and screens. Set `PICTURES=<folder>` to keep pictures of the screens. The simulator has no video player, so the test fetches what the app asks to play and moves the time along. Whether a real Roku can decode it is not tested.
