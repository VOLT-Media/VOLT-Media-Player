# VOLT for Samsung TVs (Tizen)

The Samsung app is the shared [TV launcher](../tv-launcher/README.md) with the settings
and picture in this folder. It needs a Samsung TV from 2020 (Tizen 5.5) or newer.

## Build

    cd client/apps/tv-launcher
    npm ci
    node build.mjs tizen --output ../../../.tmp/tv/tizen

This makes `VOLT-Samsung-<version>-unsigned.wgt` and the same files in `app/`. The
version comes from the root `Cargo.toml`. **A Samsung TV only installs signed apps**,
and the certificate is tied to your Samsung account and your TV, so signing happens
on your own computer.

## Install on your own TV

1. Install [Tizen Studio](https://developer.samsung.com/smarttv)
   with the TV extensions and the Samsung Certificate Extension.
2. On the TV, open **Apps**, type `12345` on the remote, switch **Developer mode** on,
   enter your computer's IP address, and restart the TV.
3. In Tizen Studio's Device Manager, connect to the TV. In Certificate Manager, create
   a Samsung certificate for it, with an author and a distributor certificate.
4. Sign and install, using the name of that certificate profile:

       tizen package -t wgt -s <profile> -- <path to app/>
       tizen install -n VOLT.wgt -t <TV name from "sdb devices"> -- <path to app/>

Never commit certificates or their passwords.

Publishing in the Samsung store needs a seller account and Samsung's review. Reading the
TV's address to search the network uses a privilege that Samsung grants at the public
level. Nothing here submits the app.
