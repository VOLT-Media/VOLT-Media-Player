# VOLT for LG TVs (webOS)

The LG app is the shared [TV launcher](../tv-launcher/README.md) with the settings and
pictures in this folder. It needs an LG TV from 2020 (webOS TV 5) or newer.

## Build

    cd client/apps/tv-launcher
    npm ci
    node build.mjs webos --output ../../../.tmp/tv/webos

This makes `app.volt.media.tv_<version>_all.ipk`. LG packages are not signed. The
version comes from the root `Cargo.toml`.

## Install on your own TV

1. Create a free LG developer account at <https://webostv.developer.lge.com>.
2. On the TV, install **Developer Mode** from the LG Content Store, sign in and switch
   **Dev Mode Status** and **Key Server** on.
3. On a computer on the same network, install LG's command-line tools, which send apps
   to a TV, and use them:

       npm install --global @webos-tools/cli
       ares-setup-device        # add the TV: its IP address, port 9922, user prisoner
       ares-novacom --device <name> --getkey
       ares-install --device <name> <path to the .ipk>
       ares-launch --device <name> app.volt.media.tv

Developer Mode expires after a while and removes the app. Extend the time in the
Developer Mode app before that happens.

Publishing in the LG Content Store needs a seller account and LG's review. Nothing
here submits the app.
