![VOLT features include movies and TV shows, continue watching, personalised recommendations, live TV and DVR, adaptive playback, and music.](resources/brand/marketing/volt-social-preview.png)

# VOLT Media Player

VOLT lets you stream your own movies, TV shows and music at home. Run **VOLT Server** on the Windows PC that can access your media, then watch in a browser or connect the **VOLT Player** app. If someone in your household already runs a server, skip straight to [Connect to a server](#connect-to-a-server).

## Downloads

**The first public release has yet to be published.** When it’s available, open the release and look under **Assets** for the package you need. [View VOLT releases on GitHub](https://github.com/VOLT-Media/VOLT-Media-Player/releases)

| What you want to do | Windows download |
| --- | --- |
| Host your library and watch in a browser | `Volt-Windows-Server.zip` |
| Watch through the desktop app using an existing server | `Volt-Windows-Client.zip` |

## Set up your library on Windows

1. Extract the entire server ZIP to a folder and open `Volt_Server.exe`. The server runs in the Windows notification area, near the clock.
2. Right-click the VOLT icon and select **Open server settings**. On the first visit, choose a username and password and select **Create owner**.
3. VOLT takes you through the rest one step at a time: libraries, posters, watching away from home, people, and your TV or phone. You can skip any step and come back to it from the dashboard.
4. To watch your first movie or episode, right-click the tray icon and select **Open Volt player**. Sign in, open **Library**, choose a title and select **Play**.

VOLT's Windows downloads aren't signed yet, so Windows may show "Unknown publisher" or "Windows protected your PC". If you downloaded VOLT from this repository's **Releases** page, select **More info**, then **Run anyway**.

VOLT reads and converts media with FFmpeg, which is included in the downloads. If server settings says that FFmpeg is missing, follow the steps shown there: until then, new files stay out of your libraries.

The [setup guide](docs/setup-guide.md) explains each step and what to do when something doesn’t work.

## Run the server with Docker

```sh
docker run -d --name volt --restart unless-stopped -p 7070:7070 \
  -v volt-data:/data -v /path/to/your/media:/media:ro \
  ghcr.io/volt-media/volt-media-player:latest
```

Create the owner account from the computer Docker runs on. Type a password, press Enter, then Ctrl+D:

```sh
docker exec -it volt /app/volt users bootstrap-owner --username YOUR_NAME --display-name "Your name" --password-stdin
```

Then open `http://SERVER_ADDRESS:7070/admin/`, sign in and follow the setup. Your files are in the `/media` folder. To update, pull the new image, remove the container and run the first command again: everything VOLT keeps is in `volt-data`. If you use a folder instead of `volt-data`, user 10001 must be able to write to it.

## Connect to a server

Keep the server PC running while you watch. On another device, join the same home network and use the server PC’s local address. The examples below use `192.168.1.50`. Replace it with your server PC’s address.

| Where you’re watching | How to connect |
| --- | --- |
| Browser on the server PC | Open [the local VOLT player](http://127.0.0.1:7070/player/). |
| Browser on another device | Open `http://192.168.1.50:7070/player/`. |
| Windows desktop app | Extract the client ZIP and open `Volt.exe`. Enter `http://127.0.0.1:7070` for a server on this PC or the server PC’s address (for example, `http://192.168.1.50:7070`). Select **Connect** and sign in. |

## Watch away from home

VOLT only answers on your home network until you choose otherwise. To change that, sign in as the server’s owner, open **Server admin**, then **Remote access**, and pick one of these:

| Choice | Good for | What it needs |
| --- | --- | --- |
| **Only at home** | Everyone who doesn’t watch elsewhere. This is the default. | Nothing. |
| **Tailscale or another private network** | You and people in your household. Nothing is opened to the internet. | The network’s app on the server and on every device that connects. |
| **A secure web address** | Sharing with people who shouldn’t have to install anything. | One open port on your router: outside port 443 to port 7443 on the server. VOLT asks the router to open it when it can. A domain is optional. |
| **I use a reverse proxy** | A server that already has Caddy, nginx, Traefik or Cloudflare Tunnel. | The proxy must send `X-Forwarded-For` and `X-Forwarded-Proto`, and allow WebSocket connections. |
| **I have my own certificate** | Certificates you already manage. | The certificate and key as PEM files on the server. VOLT picks up new files when you replace them. |

Select **Test now** on the same page to check the address, the router, the certificate and the connection. Anything that doesn’t work comes with a step to fix it.

- **Never forward port 7070.** It isn’t encrypted. Forward only the port that the page shows.
- Certificates are free, come from [Let’s Encrypt](https://letsencrypt.org/), and renew by themselves while the port stays open. The address appears in public certificate records.
- Some internet providers share one address between many homes, and then nobody can reach your router from outside. The page tells you when that’s the case. Use Tailscale instead.
- Certificates and settings are stored in the `remote-access` folder next to VOLT’s database. Don’t share that folder, because it holds the private key.

## Play on your TV from your phone

Select the cast icon in the player or at the top of any page, then choose a screen. Your phone or computer becomes the remote: play, pause, seek, volume, audio, subtitles and next episode.

| Screen | What you need |
| --- | --- |
| VOLT on a TV or another device | Open VOLT there and sign in to the same account. On a TV, the remote also has arrows and a keyboard. |
| Chromecast, or a TV with Google Cast | The device is on the same home network as the VOLT server. The server finds it and sends the video itself, so this works in any browser, also on an iPhone. |
| Apple TV, or a TV with AirPlay | On an Apple TV, you can use the [VOLT app](client/apps/tv/appletv/README.md), which you build yourself for now. To send from another device, play the title in Safari on an iPhone, iPad or Mac, then select the cast icon and **AirPlay**. |
| Roku | Use the [VOLT app](client/apps/tv/roku/README.md), which you put on the Roku yourself for now. |

A Chromecast fetches the video from the server, so the server must accept connections from your home network (it does by default in the Windows server and in Docker). Extra settings, as environment variables of the server:

| Variable | Use it when |
| --- | --- |
| `VOLT_CAST_DEVICES` | The server can’t find your Chromecast, for example in a Docker bridge network. List addresses: `Living Room=192.168.1.20, Bedroom=192.168.1.21`. |
| `VOLT_CAST_BASE_URL` | The Chromecast can’t reach the server at the address the server picked. Set the address your TV should use, such as `http://192.168.1.50:7070`. Docker with a bridge network needs this. |
| `VOLT_CAST_ENABLED` | Set to `false` to turn Chromecast off. |

## Hear about new episodes

VOLT can tell you about new episodes of shows you watch, finished recordings and, for people who look after the server, server problems. They appear under the bell in the player. Choose what you hear about in Settings, under Notifications, or press the bell on a show's page.

Turn on **Alerts on this device** to hear about them while VOLT is closed:

- In a browser, this needs a secure (`https`) address; see [Watch away from home](#watch-away-from-home).
- The Android phone, iPhone, iPad and Mac apps ask your server for news about every 15 minutes while they can reach it. Android, iPhone and iPad may delay this to save battery.

## Keep VOLT up to date

Open **About & updates** in server settings to see your version and whether a newer one exists. The server asks GitHub for VOLT’s release list once a day and sends nothing about you or your library. You can switch this off on the same page. VOLT never installs an update by itself.

## Documentation

| Page | For |
| --- | --- |
| [Set up your VOLT server](docs/setup-guide.md) | New server owners |
| [How VOLT protects a server](docs/security/README.md) | Owners who want to know how access works |
| [Talking to a VOLT server](docs/api/README.md) | People who write apps and scripts, with a page about [webhooks](docs/api/webhooks.md) |
| [Making a plugin for VOLT](docs/plugins/README.md) and [Kodi add-ons](plugins/kodi/README.md) | Adding to a server |
| [Contributing](CONTRIBUTING.md), [releasing](docs/release/README.md), [decisions](docs/ADR/README.md) and [proposals](docs/RFC/README.md) | People who work on VOLT |
| [Changelog](CHANGELOG.md) | What is new |
| [Security policy](SECURITY.md) | Reporting a vulnerability |

## Licence

VOLT is licensed under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), whichever you prefer. The packages also include other people’s software under its own licences, listed in the `THIRD-PARTY-NOTICES.txt` that comes with each one.
