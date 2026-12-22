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
3. Open **Libraries** and select **+ Add library**. Choose the media type, give the library a name, enter the path to its folder on the server PC and select **Add library**. VOLT starts scanning automatically.
4. To watch your first movie or episode, right-click the tray icon and select **Open Volt player**. Sign in, open **Library**, choose a title and select **Play**.

If the server package lacks FFmpeg and FFprobe, configure their locations in server settings before scanning your library or playing files that need transcoding.

## Play your games

VOLT can play your own retro game files in the player, with no extra software. It supports NES, Super Nintendo, Game Boy, Game Boy Color and Game Boy Advance, Nintendo 64, Nintendo DS, Virtual Boy, Master System, Mega Drive/Genesis, Game Gear, PlayStation, PC Engine, Atari 2600, 7800 and Lynx, Neo Geo Pocket and WonderSwan.

1. In server settings, open **Libraries**, select **+ Add library** and choose **Games** as the content type.
2. Sort your games into folders named after each console, such as `NES`, `SNES` or `PlayStation`. Games with a console-specific file type, such as `.nes` or `.gba`, are found anywhere in the library. ZIP files and disc images need to be in a console folder. For PlayStation, use `.chd` or `.pbp` files, or a ZIP of the `.cue` and `.bin` files.
3. Put any BIOS files your games need, such as `scph5501.bin` for PlayStation or `gba_bios.bin`, in a folder named `BIOS`.
4. In the player, open **Games** and choose a game. Keyboards and game controllers both work. Saves stay in the browser you play on.

VOLT doesn't include or download any games or BIOS files. Only use files you have the right to play. The built-in emulator is [EmulatorJS](https://github.com/EmulatorJS/EmulatorJS) with libretro cores, licensed under the GPL-3.0. Its licence ships with the server, in the player's `emulatorjs` folder.

## Connect to a server

Keep the server PC running while you watch. On another device, join the same home network and use the server PC’s local address. The examples below use `192.168.1.50`. Replace it with your server PC’s address.

| Where you’re watching | How to connect |
| --- | --- |
| Browser on the server PC | Open [the local VOLT player](http://127.0.0.1:7070/player/). |
| Browser on another device | Open `http://192.168.1.50:7070/player/`. |
| Windows desktop app | Extract the client ZIP and open `Volt.exe`. Enter `http://127.0.0.1:7070` for a server on this PC or the server PC’s address (for example, `http://192.168.1.50:7070`). Select **Connect** and sign in. |

## Play on your TV from your phone

Select the cast icon in the player or at the top of any page, then choose a screen. Your phone or computer becomes the remote: play, pause, seek, volume, audio, subtitles and next episode.

| Screen | What you need |
| --- | --- |
| VOLT on a TV or another device | Open VOLT there and sign in to the same account. On a TV, the remote also has arrows and a keyboard. |
| Chromecast, or a TV with Google Cast | The device is on the same home network as the VOLT server. The server finds it and sends the video itself, so this works in any browser, also on an iPhone. |
| Apple TV, or a TV with AirPlay | Play the title in Safari on an iPhone, iPad or Mac, then select the cast icon and **AirPlay**. |

A Chromecast fetches the video from the server, so the server must accept connections from your home network (it does by default in the Windows server and in Docker). Extra settings, as environment variables of the server:

| Variable | Use it when |
| --- | --- |
| `VOLT_CAST_DEVICES` | The server can’t find your Chromecast, for example in a Docker bridge network. List addresses: `Living Room=192.168.1.20, Bedroom=192.168.1.21`. |
| `VOLT_CAST_BASE_URL` | The Chromecast can’t reach the server at the address the server picked. Set the address your TV should use, such as `http://192.168.1.50:7070`. Docker with a bridge network needs this. |
| `VOLT_CAST_ENABLED` | Set to `false` to turn Chromecast off. |
