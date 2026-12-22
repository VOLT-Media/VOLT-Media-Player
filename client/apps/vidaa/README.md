# VOLT for VIDAA (Hisense) TVs

VIDAA apps are websites, not installed packages. This one is the shared
[TV launcher](../tv-launcher/README.md), hosted by whoever holds the VIDAA partner account:

    cd client/apps/tv-launcher
    npm ci
    node build.mjs vidaa --output ../../../.tmp/tv/vidaa

Host the `app/` folder. It asks for the server's address and opens the player from that
server, which already includes the build for older TV browsers. Hosted on `https://`, it
cannot search the home network or check a server before opening it, because browsers do
not let secure pages read insecure ones. Where the TV has a browser, opening
`http://<server>:7070/player/` works without the launcher.

Store listing, development access and the rules for opening other addresses need VIDAA
partner access. This has never run on a VIDAA TV and is not certified.
