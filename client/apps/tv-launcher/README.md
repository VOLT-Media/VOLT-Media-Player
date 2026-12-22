# TV launcher

The app that Samsung, LG and VIDAA TVs install. It finds the viewer's VOLT server and
then opens the player **that the server itself provides**, so the app does not need a
store update whenever the player changes, and the two always match.

- `app/servers.js`: which addresses are allowed, searching the network, remembered servers
- `app/launcher.js`: the screens and the remote
- `build.mjs`: packages; settings and pictures come from [`../tizen`](../tizen/README.md)
  and [`../webos`](../webos/README.md)

`app/` runs exactly as written on browsers back to Chromium 68, so keep it to ES5 and
to CSS from 2018 (no flex `gap`, `inset` or `min()`).

## How it works

1. With a remembered server it connects by itself. Back during **Connecting** shows the
   list instead.
2. The first time, it reads the TV's address and tries port 7070 on each neighbour. An
   address can also be typed.
3. A server is recognised by a picture, `/player/volt-server.svg`, 73 by 19 pixels. Pages
   may show pictures from anywhere, so servers need no special permission for this.
4. It opens `/player/?tv-app=tizen|webos|vidaa` in the same window. The player's half is
   `client/apps/web/src/television-app.tsx`: remote keys, the exit question and **Use a
   different server**, which goes back to this page.

Like every VOLT app, it uses `http://` only on the home network and `https://` elsewhere.

## Checks

    npm test

runs the unit tests and packs all three apps. This opens the packed LG app in Chromium
68 and, with remote keys only, finds a new server, signs in and exits:

    VOLT_E2E_SERVER_BINARY=… VOLT_TV_BROWSER=… node older-browser.check.mjs

## Not yet tested on real TVs

Everything above was tested in Chromium versions that match TVs from 2020 to 2024, with stand-ins for
the calls that only exist on a TV. These need a real one:

- installing, starting and exiting; whether Samsung lets the app open the server's page,
  and still gives that page its own calls and remote keys (`tizen`)
- the TV's address and so the network search; the on-screen keyboard
- the screen saver during playback, returning after standby, and switching inputs
- speed and memory on a cheap or old TV
- HEVC, HDR, Dolby Vision, surround sound, and subtitles over real video
- approval by either store
